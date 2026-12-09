// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.fasterxml.jackson.databind.node.ObjectNode;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.Base64;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Optional;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.function.Function;
import java.util.regex.Pattern;
import lombok.extern.jbosslog.JBossLog;

/**
 * Reads the printed middle name of a passport with the {@code viz-ocr} service, which reads the
 * visual zone of the photo the Scanovate OCR service read the machine readable zone from. A
 * Philippine passport's machine readable zone has no middle name.
 *
 * <p>The service is advisory: {@link #read} never throws, and any failure, timeout or unexpected
 * answer gives a {@link Tier#C} result, which keeps the flow as it is without the service.
 *
 * <p>Configured with the environment: {@value #URL_ENV} (default {@value #DEFAULT_URL}), {@value
 * #TIMEOUT_ENV} in milliseconds (default {@value #DEFAULT_TIMEOUT_MS}) and {@value #ENABLED_ENV}
 * ({@code false} skips the call).
 *
 * <p>Nothing it logs or returns for audit holds a name, number, date or image.
 */
@JBossLog
public class VizOcrClient {
  static final String URL_ENV = "VIZ_OCR_URL";
  static final String TIMEOUT_ENV = "VIZ_OCR_TIMEOUT_MS";
  static final String ENABLED_ENV = "VIZ_OCR_ENABLED";
  static final String DEFAULT_URL = "http://viz-ocr:5080";
  static final int DEFAULT_TIMEOUT_MS = 4000;
  static final String READ_PATH = "/v1/read";
  static final String MIDDLE_NAME = "middle_name";

  private static final ObjectMapper MAPPER = new ObjectMapper();
  private static final Pattern ISO_DATE = Pattern.compile("(\\d{2})(\\d{2})-(\\d{2})-(\\d{2})");
  private static final Pattern MRZ_DATE = Pattern.compile("\\d{6}");
  private static final Pattern REASON = Pattern.compile("[a-z0-9_]{1,40}");

  /** How sure the service is of what it read. */
  public enum Tier {
    /** Prefilled, the voter confirms. */
    A,
    /** Read with less certainty, but prefilled like A: the voter confirms. */
    B,
    /** Not used: the flow is the same as without the service. */
    C;

    static Tier parse(String value) {
      return switch (value == null ? "" : value) {
        case "A" -> A;
        case "B" -> B;
        default -> C;
      };
    }
  }

  /** Why a result is what it is, without any value read: safe to record. */
  public enum Outcome {
    READ("read"),
    DISABLED("disabled"),
    TIMEOUT("timeout"),
    HTTP_ERROR("http_error"),
    INVALID_RESPONSE("invalid_response"),
    IO_ERROR("io_error");

    private final String value;

    Outcome(String value) {
      this.value = value;
    }

    public String value() {
      return value;
    }
  }

  /**
   * What the service read.
   *
   * @param present whether the passport prints a middle name; empty when the service is unsure
   * @param value the printed form, empty string when {@code present} is false
   * @param folded the ASCII form of {@code value}
   * @param distances calibration distance of each machine readable zone name to the printed one
   * @param serviceMs total time the service reports
   * @param elapsedMs time Keycloak waited
   * @param reason the first reason the service gives, if it's a plain token
   */
  public record Result(
      Tier tier,
      Outcome outcome,
      Optional<Boolean> present,
      Optional<String> value,
      Optional<String> folded,
      Map<String, Integer> distances,
      Optional<Long> serviceMs,
      long elapsedMs,
      Optional<String> reason) {

    static Result tierC(Outcome outcome, long elapsedMs) {
      return new Result(
          Tier.C,
          outcome,
          Optional.empty(),
          Optional.empty(),
          Optional.empty(),
          Map.of(),
          Optional.empty(),
          elapsedMs,
          Optional.empty());
    }

    /** Whether the voter gets the middle name prefilled. */
    public boolean usable() {
      return tier != Tier.C && present.isPresent() && value.isPresent();
    }
  }

  private final boolean enabled;
  private final URI endpoint;
  private final Duration timeout;
  private final HttpClient http;

  public VizOcrClient(boolean enabled, String baseUrl, Duration timeout) {
    this.enabled = enabled;
    String base = baseUrl == null || baseUrl.isBlank() ? DEFAULT_URL : baseUrl.trim();
    this.endpoint = endpoint(base);
    this.timeout = timeout;
    this.http = enabled ? HttpClient.newBuilder().connectTimeout(timeout).build() : null;
  }

  /** A client configured with the given environment, such as {@code System::getenv}. */
  public static VizOcrClient fromEnv(Function<String, String> env) {
    boolean enabled = !"false".equalsIgnoreCase(trimmed(env.apply(ENABLED_ENV)));
    int timeoutMs = ScanovateAuthenticator.parseInt(env.apply(TIMEOUT_ENV), DEFAULT_TIMEOUT_MS);
    if (timeoutMs <= 0) timeoutMs = DEFAULT_TIMEOUT_MS;
    return new VizOcrClient(enabled, env.apply(URL_ENV), Duration.ofMillis(timeoutMs));
  }

  /** A client that never calls the service. */
  public static VizOcrClient disabled() {
    return new VizOcrClient(false, DEFAULT_URL, Duration.ofMillis(DEFAULT_TIMEOUT_MS));
  }

  public boolean enabled() {
    return enabled;
  }

  long timeoutMs() {
    return timeout.toMillis();
  }

  /**
   * Reads the middle name from the untouched photo of the document, given what Scanovate read from
   * its machine readable zone. Never throws.
   *
   * @param image the photo Scanovate read the document from
   * @param reading the combined Scanovate results, see {@link OcrResults}
   * @param documentType the document type the voter chose, such as {@code philippinePassport}
   */
  public Result read(byte[] image, JsonNode reading, String documentType) {
    long start = System.nanoTime();
    if (!enabled || endpoint == null) {
      return Result.tierC(Outcome.DISABLED, 0);
    }
    try {
      String body = MAPPER.writeValueAsString(request(image, reading, documentType));
      HttpRequest request =
          HttpRequest.newBuilder(endpoint)
              .timeout(timeout)
              .header("Content-Type", "application/json")
              .POST(HttpRequest.BodyPublishers.ofString(body, StandardCharsets.UTF_8))
              .build();
      CompletableFuture<HttpResponse<String>> pending =
          http.sendAsync(request, HttpResponse.BodyHandlers.ofString(StandardCharsets.UTF_8));
      HttpResponse<String> response;
      try {
        response = pending.get(timeout.toMillis(), TimeUnit.MILLISECONDS);
      } catch (TimeoutException e) {
        pending.cancel(true);
        return Result.tierC(Outcome.TIMEOUT, elapsed(start));
      }
      if (response.statusCode() != 200) {
        log.warnv("viz-ocr: http status {0}", response.statusCode());
        return Result.tierC(Outcome.HTTP_ERROR, elapsed(start));
      }
      return parse(response.body(), elapsed(start));
    } catch (InterruptedException e) {
      Thread.currentThread().interrupt();
      return Result.tierC(Outcome.IO_ERROR, elapsed(start));
    } catch (Exception e) {
      boolean timedOut = hasCause(e, java.net.http.HttpTimeoutException.class);
      log.warnv("viz-ocr: {0}", timedOut ? "timeout" : e.getClass().getSimpleName());
      return Result.tierC(timedOut ? Outcome.TIMEOUT : Outcome.IO_ERROR, elapsed(start));
    }
  }

  /** The request of the contract: the photo, and the machine readable zone fields as expected. */
  static ObjectNode request(byte[] image, JsonNode reading, String documentType) {
    ObjectNode request = MAPPER.createObjectNode();
    request.put("document_type", documentType);
    request.put("image", Base64.getEncoder().encodeToString(image));
    JsonNode fields = reading == null ? MAPPER.nullNode() : reading.path(OcrResults.OCR_PROCESS);
    ObjectNode expect = request.putObject("expect");
    expect.put("surname", text(fields, "last_name_english"));
    expect.put("given_names", text(fields, "first_name_english"));
    expect.put("date_of_birth", mrzDate(text(fields, "date_of_birth")));
    expect.put("document_number", text(fields, "document_number"));
    request.putArray("fields").add(MIDDLE_NAME);
    return request;
  }

  /** Reads a response of the service; anything unexpected gives tier C. */
  static Result parse(String body, long elapsedMs) {
    JsonNode root;
    try {
      root = MAPPER.readTree(body);
    } catch (Exception e) {
      return Result.tierC(Outcome.INVALID_RESPONSE, elapsedMs);
    }
    if (root == null || !root.isObject() || !root.path("tier").isTextual()) {
      return Result.tierC(Outcome.INVALID_RESPONSE, elapsedMs);
    }
    Tier tier = Tier.parse(root.path("tier").asText());
    JsonNode field = root.path("fields").path(MIDDLE_NAME);
    JsonNode presentNode = field.path("present");
    Optional<Boolean> present =
        presentNode.isBoolean() ? Optional.of(presentNode.asBoolean()) : Optional.empty();
    Optional<String> value = Optional.empty();
    Optional<String> folded = Optional.empty();
    if (present.isPresent() && present.get()) {
      value = nonBlank(field.path("value"));
      folded = nonBlank(field.path("folded")).or(() -> Optional.empty());
      if (value.isEmpty()) present = Optional.empty();
    } else if (present.isPresent()) {
      value = Optional.of("");
      folded = Optional.of("");
    }
    // A tier without a definite answer is no answer.
    if (present.isEmpty()) tier = Tier.C;

    Map<String, Integer> distances = new LinkedHashMap<>();
    root.path("calibration")
        .properties()
        .forEach(
            entry -> {
              JsonNode distance = entry.getValue().path("distance");
              if (distance.isIntegralNumber() && REASON.matcher(entry.getKey()).matches()) {
                distances.put(entry.getKey(), Math.max(0, Math.min(99, distance.asInt())));
              }
            });
    JsonNode total = root.path("timings_ms").path("total");
    Optional<Long> serviceMs =
        total.isNumber() ? Optional.of(Math.max(0, total.asLong())) : Optional.empty();
    Optional<String> reason = Optional.empty();
    JsonNode reasons = root.path("reasons");
    if (reasons.isArray() && !reasons.isEmpty() && reasons.get(0).isTextual()) {
      String first = reasons.get(0).asText();
      if (REASON.matcher(first).matches()) reason = Optional.of(first);
    }
    return new Result(
        tier,
        Outcome.READ,
        tier == Tier.C ? Optional.empty() : present,
        tier == Tier.C ? Optional.empty() : value,
        tier == Tier.C ? Optional.empty() : folded,
        Map.copyOf(distances),
        serviceMs,
        elapsedMs,
        reason);
  }

  /** {@code yyyy-MM-dd} (as {@link OcrResults} converts it) back to the zone's {@code yyMMdd}. */
  static String mrzDate(String date) {
    if (date == null) return null;
    var iso = ISO_DATE.matcher(date);
    if (iso.matches()) return iso.group(2) + iso.group(3) + iso.group(4);
    return MRZ_DATE.matcher(date).matches() ? date : null;
  }

  private static URI endpoint(String base) {
    try {
      String trimmed = base.endsWith("/") ? base.substring(0, base.length() - 1) : base;
      return URI.create(trimmed + READ_PATH);
    } catch (IllegalArgumentException e) {
      log.warn("viz-ocr: invalid service URL, the service is not used");
      return null;
    }
  }

  private static String text(JsonNode fields, String name) {
    JsonNode value = fields.path(name);
    return value.isValueNode() && !value.isNull() && !value.asText().isBlank()
        ? value.asText().trim()
        : null;
  }

  private static Optional<String> nonBlank(JsonNode node) {
    return node.isTextual() && !node.asText().isBlank()
        ? Optional.of(node.asText().trim())
        : Optional.empty();
  }

  private static String trimmed(String value) {
    return value == null ? "" : value.trim();
  }

  private static long elapsed(long start) {
    return TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - start);
  }

  private static boolean hasCause(Throwable error, Class<? extends Throwable> type) {
    for (Throwable cause = error; cause != null; cause = cause.getCause()) {
      if (type.isInstance(cause)) return true;
    }
    return false;
  }
}
