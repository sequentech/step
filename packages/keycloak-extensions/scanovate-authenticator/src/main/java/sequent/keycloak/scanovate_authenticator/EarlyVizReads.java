// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import com.fasterxml.jackson.databind.JsonNode;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.time.Clock;
import java.time.Duration;
import java.util.Map;
import java.util.Optional;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import lombok.extern.jbosslog.JBossLog;

/**
 * Reads the middle name with viz-ocr as soon as the OCR result callback brings the document, while
 * the voter goes on with Liveness Plus, so that the capture doesn't wait for it.
 *
 * <p>The capture page registers its OCR token with the auth session and tab it belongs to and the
 * document type ({@link #expect}). When the OCR result of that token reaches this Keycloak node,
 * {@link #start} runs the read on a small bounded pool. The capture then {@link #take}s it only if
 * it is for the same auth session and tab and was read from exactly the same request (photo, MRZ
 * fields and document type); otherwise, or on another node, if the pool was full, or if the read
 * isn't in time, the capture reads synchronously as before. Entries expire, and are removed on use,
 * retry and reset. Holds no names or images beyond the pending read, and logs none.
 */
@JBossLog
final class EarlyVizReads {
  static final Duration LIFESPAN = Duration.ofMinutes(10);
  static final int MAX_ENTRIES = 512;

  static final EarlyVizReads SHARED = new EarlyVizReads(defaultExecutor(), Clock.systemUTC());

  private record Entry(
      String owner,
      String documentType,
      VizOcrClient client,
      long createdMs,
      String requestHash,
      CompletableFuture<VizOcrClient.Result> result,
      CompletableFuture<Long> startedMs) {}

  private final Map<String, Entry> entries = new ConcurrentHashMap<>();
  private final Executor executor;
  private final Clock clock;

  EarlyVizReads(Executor executor, Clock clock) {
    this.executor = executor;
    this.clock = clock;
  }

  private static Executor defaultExecutor() {
    ThreadPoolExecutor pool =
        new ThreadPoolExecutor(
            2,
            2,
            60,
            TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(16),
            runnable -> {
              Thread thread = new Thread(runnable, "viz-ocr-early-read");
              thread.setDaemon(true);
              return thread;
            },
            new ThreadPoolExecutor.AbortPolicy());
    pool.allowCoreThreadTimeOut(true);
    return pool;
  }

  /** Registers the OCR token of a capture page, replacing nothing else. */
  void expect(String token, String owner, String documentType, VizOcrClient client) {
    if (token == null || owner == null || !client.enabled()) {
      return;
    }
    purgeExpired();
    if (entries.size() >= MAX_ENTRIES) {
      return;
    }
    entries.put(
        token,
        new Entry(
            owner,
            documentType,
            client,
            clock.millis(),
            null,
            new CompletableFuture<>(),
            new CompletableFuture<>()));
  }

  /**
   * Starts the read of the token's document in the background, once, if the token was registered
   * and hasn't expired. Never throws.
   */
  void start(String token, byte[] photo, JsonNode reading) {
    Entry entry = token == null ? null : entries.get(token);
    if (entry == null || expired(entry) || entry.requestHash() != null) {
      return;
    }
    String hash = requestHash(photo, reading, entry.documentType());
    Entry started =
        new Entry(
            entry.owner(),
            entry.documentType(),
            entry.client(),
            entry.createdMs(),
            hash,
            entry.result(),
            entry.startedMs());
    if (!entries.replace(token, entry, started)) {
      return;
    }
    try {
      executor.execute(
          () -> {
            if (!started.startedMs().complete(clock.millis())) {
              return; // Cancelled before it ran.
            }
            try {
              started.result().complete(entry.client().read(photo, reading, entry.documentType()));
            } catch (RuntimeException e) {
              started.result().completeExceptionally(e); // The capture reads it.
            }
          });
    } catch (RejectedExecutionException e) {
      log.info("viz-ocr early read: pool full, the capture reads it");
      entries.remove(token, started);
    }
  }

  /**
   * The early read of the token, if it was started for this owner from exactly this request,
   * waiting for it at most until the client's timeout from when it started. Empty otherwise: the
   * caller then reads synchronously. Removes the entry.
   */
  Optional<VizOcrClient.Result> take(
      String token,
      String owner,
      byte[] photo,
      JsonNode reading,
      String documentType,
      long timeoutMs) {
    Entry entry = token == null ? null : entries.remove(token);
    if (entry == null
        || expired(entry)
        || entry.requestHash() == null
        || !entry.owner().equals(owner)
        || !java.util.Objects.equals(entry.documentType(), documentType)
        || !entry.requestHash().equals(requestHash(photo, reading, documentType))) {
      cancel(entry);
      return Optional.empty();
    }
    // A read still queued is cancelled: the synchronous read is no slower.
    if (entry.startedMs().complete(-1L)) {
      return Optional.empty();
    }
    long startedMs = entry.startedMs().getNow(-1L);
    long waitMs = Math.max(0, timeoutMs + 250 - (clock.millis() - startedMs));
    try {
      return Optional.of(entry.result().get(waitMs, TimeUnit.MILLISECONDS));
    } catch (InterruptedException e) {
      Thread.currentThread().interrupt();
      return Optional.empty();
    } catch (ExecutionException | TimeoutException e) {
      return Optional.empty();
    }
  }

  /** Forgets the token's read, such as on a retry or a new capture page. */
  void discard(String token) {
    if (token != null) {
      cancel(entries.remove(token));
    }
  }

  int size() {
    return entries.size();
  }

  private static void cancel(Entry entry) {
    if (entry != null) {
      entry.startedMs().complete(-1L);
    }
  }

  private boolean expired(Entry entry) {
    return clock.millis() - entry.createdMs() > LIFESPAN.toMillis();
  }

  private void purgeExpired() {
    entries.entrySet().removeIf(e -> expired(e.getValue()));
  }

  /** A digest of the request viz-ocr gets: the same photo, MRZ fields and document type. */
  static String requestHash(byte[] photo, JsonNode reading, String documentType) {
    try {
      MessageDigest digest = MessageDigest.getInstance("SHA-256");
      digest.update(
          VizOcrClient.request(photo, reading, documentType)
              .toString()
              .getBytes(StandardCharsets.UTF_8));
      return java.util.HexFormat.of().formatHex(digest.digest());
    } catch (NoSuchAlgorithmException e) {
      throw new IllegalStateException(e);
    }
  }
}
