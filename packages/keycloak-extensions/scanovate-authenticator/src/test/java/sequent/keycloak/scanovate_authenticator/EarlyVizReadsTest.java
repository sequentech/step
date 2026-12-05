// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.time.Clock;
import java.time.Instant;
import java.time.ZoneOffset;
import java.util.Optional;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import org.junit.jupiter.api.Test;

/** Synthetic data only: no real names, numbers or images. */
class EarlyVizReadsTest {
  private static final String TOKEN = "ocr-token";
  private static final String OWNER = "root-session/tab";
  private static final String DOC = "philippinePassport";
  private static final byte[] PHOTO = {1, 2, 3, 4};

  private final MutableClock clock = new MutableClock();

  private static JsonNode reading(String surname) throws Exception {
    return new ObjectMapper()
        .readTree(
            "{\"ocr\":{\"last_name_english\":\""
                + surname
                + "\",\"first_name_english\":\"SAMPLE\",\"document_number\":\"X0000000A\"}}");
  }

  @Test
  void precomputedResultIsUsedWithoutASecondCall() throws Exception {
    try (VizOcrStub stub = new VizOcrStub()) {
      stub.answer(200, VizOcrStub.middleName("A", "SAMPLEMID", "SAMPLEMID"));
      EarlyVizReads reads = new EarlyVizReads(Runnable::run, clock);
      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      reads.start(TOKEN, PHOTO, reading("SURNAME"));
      assertEquals(1, stub.requests().size());

      Optional<VizOcrClient.Result> result =
          reads.take(TOKEN, OWNER, PHOTO, reading("SURNAME"), DOC, 2000);

      assertEquals(VizOcrClient.Tier.A, result.orElseThrow().tier());
      assertEquals(1, stub.requests().size());
      assertEquals(0, reads.size());
    }
  }

  @Test
  void mismatchedOrAbsentResultFallsBack() throws Exception {
    try (VizOcrStub stub = new VizOcrStub()) {
      stub.answer(200, VizOcrStub.middleName("A", "SAMPLEMID", "SAMPLEMID"));
      EarlyVizReads reads = new EarlyVizReads(Runnable::run, clock);
      assertTrue(reads.take(TOKEN, OWNER, PHOTO, reading("SURNAME"), DOC, 2000).isEmpty());

      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      reads.start(TOKEN, PHOTO, reading("SURNAME"));
      assertTrue(reads.take(TOKEN, OWNER, PHOTO, reading("OTHER"), DOC, 2000).isEmpty());

      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      reads.start(TOKEN, PHOTO, reading("SURNAME"));
      assertTrue(
          reads.take(TOKEN, OWNER, new byte[] {9}, reading("SURNAME"), DOC, 2000).isEmpty());

      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      reads.start(TOKEN, PHOTO, reading("SURNAME"));
      assertTrue(
          reads.take(TOKEN, "other/tab", PHOTO, reading("SURNAME"), DOC, 2000).isEmpty());

      // Registered but never started, such as when the callback reached another node.
      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      assertTrue(reads.take(TOKEN, OWNER, PHOTO, reading("SURNAME"), DOC, 2000).isEmpty());
    }
  }

  @Test
  void retryDiscardsTheEntry() throws Exception {
    try (VizOcrStub stub = new VizOcrStub()) {
      stub.answer(200, VizOcrStub.noMiddleName());
      EarlyVizReads reads = new EarlyVizReads(Runnable::run, clock);
      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      reads.start(TOKEN, PHOTO, reading("SURNAME"));

      reads.discard(TOKEN);

      assertEquals(0, reads.size());
      assertTrue(reads.take(TOKEN, OWNER, PHOTO, reading("SURNAME"), DOC, 2000).isEmpty());
    }
  }

  @Test
  void expiredEntryIsIgnored() throws Exception {
    try (VizOcrStub stub = new VizOcrStub()) {
      stub.answer(200, VizOcrStub.noMiddleName());
      EarlyVizReads reads = new EarlyVizReads(Runnable::run, clock);
      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      reads.start(TOKEN, PHOTO, reading("SURNAME"));

      clock.advance(EarlyVizReads.LIFESPAN.toMillis() + 1);

      assertTrue(reads.take(TOKEN, OWNER, PHOTO, reading("SURNAME"), DOC, 2000).isEmpty());
    }
  }

  @Test
  void fullExecutorFallsBack() throws Exception {
    try (VizOcrStub stub = new VizOcrStub()) {
      Executor full =
          task -> {
            throw new RejectedExecutionException();
          };
      EarlyVizReads reads = new EarlyVizReads(full, clock);
      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      reads.start(TOKEN, PHOTO, reading("SURNAME"));

      assertEquals(0, reads.size());
      assertEquals(0, stub.requests().size());
      assertTrue(reads.take(TOKEN, OWNER, PHOTO, reading("SURNAME"), DOC, 2000).isEmpty());
    }
  }

  @Test
  void queuedReadIsCancelledAndFallsBack() throws Exception {
    try (VizOcrStub stub = new VizOcrStub()) {
      Runnable[] queued = new Runnable[1];
      EarlyVizReads reads = new EarlyVizReads(task -> queued[0] = task, clock);
      reads.expect(TOKEN, OWNER, DOC, stub.client(2000));
      reads.start(TOKEN, PHOTO, reading("SURNAME"));

      assertTrue(reads.take(TOKEN, OWNER, PHOTO, reading("SURNAME"), DOC, 2000).isEmpty());
      queued[0].run();
      assertEquals(0, stub.requests().size());
    }
  }

  @Test
  void disabledClientDoesNothing() throws Exception {
    EarlyVizReads reads = new EarlyVizReads(Runnable::run, clock);
    reads.expect(TOKEN, OWNER, DOC, VizOcrClient.disabled());
    assertEquals(0, reads.size());
  }

  private static final class MutableClock extends Clock {
    private long millis = 1_000_000;

    void advance(long delta) {
      millis += delta;
    }

    @Override
    public long millis() {
      return millis;
    }

    @Override
    public Instant instant() {
      return Instant.ofEpochMilli(millis);
    }

    @Override
    public ZoneOffset getZone() {
      return ZoneOffset.UTC;
    }

    @Override
    public Clock withZone(java.time.ZoneId zone) {
      return this;
    }
  }
}
