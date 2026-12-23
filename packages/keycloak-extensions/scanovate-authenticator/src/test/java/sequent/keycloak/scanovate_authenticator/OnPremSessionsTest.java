// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.node.ObjectNode;
import java.util.ArrayList;
import java.util.Base64;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import org.junit.jupiter.api.Test;
import sequent.keycloak.scanovate_authenticator.OnPremSessions.RecordOutcome;
import sequent.keycloak.scanovate_authenticator.OnPremSessions.SessionResult;

class OnPremSessionsTest {
  static final byte[] JPEG = {(byte) 0xFF, (byte) 0xD8, (byte) 0xFF, (byte) 0xE0, 0, 0x10};
  private static final String SECRET = "callback-secret";
  private static final String CASE_ID = "proc-1";

  /** In-memory stand-in for Keycloak's single-use object store. */
  static class MemoryStore implements SessionStore {
    final Map<String, Map<String, String>> entries = new HashMap<>();

    @Override
    public void put(String key, long lifespanSeconds, Map<String, String> value) {
      entries.put(key, Map.copyOf(value));
    }

    @Override
    public Map<String, String> get(String key) {
      return entries.get(key);
    }

    @Override
    public void remove(String key) {
      entries.remove(key);
    }
  }

  private final MemoryStore store = new MemoryStore();
  private final List<Long> sleeps = new ArrayList<>();
  private final OnPremSessions sessions =
      new OnPremSessions(OnPremService.LIVENESS, store, sleeps::add);

  /**
   * Result callback of a Liveness Plus session whose injection check passed along with the
   * presentation check, as in full mode.
   */
  static String result(String status, boolean passed, byte[] image) {
    return result(status, passed, passed, String.valueOf(passed), image);
  }

  static String result(
      String status,
      boolean livenessPassed,
      boolean presentationPassed,
      String injectionPassed,
      byte[] image) {
    String imageField =
        image == null
            ? ""
            : ", \"image\": \"%s\"".formatted(Base64.getEncoder().encodeToString(image));
    String processingResult =
        ("{\"liveness_check_passed\": %s, \"presentation_attack_check_passed\": %s,"
                + " \"injection_attack_check_passed\": %s%s}")
            .formatted(livenessPassed, presentationPassed, injectionPassed, imageField);
    return """
        {"message_type": "result", "status": "%s",
         "scan": {"processing_result": %s},
         "onprem_params": {"case_id": "proc-1"}}
        """
        .formatted(status, processingResult);
  }

  static final String START =
      """
      {"message_type": "start", "status": "session_started",
       "onprem_params": {"case_id": "proc-1"}}
      """;

  @Test
  void tokensAreRandomAndUrlSafe() {
    String first = sessions.create(CASE_ID, SECRET);
    String second = sessions.create(CASE_ID, SECRET);

    assertNotEquals(first, second);
    assertTrue(first.matches("[A-Za-z0-9_-]{43}"), first);
  }

  @Test
  void verifiesTheTokenOfTheCase() {
    String token = sessions.create(CASE_ID, SECRET);

    assertTrue(sessions.verify(token, CASE_ID, SECRET));
  }

  @Test
  void rejectsUnknownTokensWrongCasesAndWrongSecrets() {
    String token = sessions.create(CASE_ID, SECRET);

    assertFalse(sessions.verify("unknown", CASE_ID, SECRET));
    assertFalse(sessions.verify(token, "proc-2", SECRET));
    assertFalse(sessions.verify(token, CASE_ID, "wrong"));
    assertFalse(sessions.verify(token, CASE_ID, null));
    assertFalse(sessions.verify(null, CASE_ID, SECRET));
  }

  @Test
  void caseIdIsOptionalWhenVerifying() {
    String token = sessions.create(CASE_ID, SECRET);

    assertTrue(sessions.verify(token, null, SECRET));
  }

  @Test
  void limitsTheLivenessSessionsOfAToken() {
    String token = sessions.create(CASE_ID, SECRET);

    for (int i = 0; i < OnPremSessions.MAX_SESSIONS_PER_TOKEN; i++) {
      assertTrue(sessions.verify(token, CASE_ID, SECRET));
    }
    assertFalse(sessions.verify(token, CASE_ID, SECRET));
  }

  @Test
  void recordsAPassedResultWithItsImage() {
    String token = sessions.create(CASE_ID, SECRET);

    assertEquals(RecordOutcome.RECORDED, sessions.record(token, SECRET, TestJson.json(START)));
    assertEquals(
        RecordOutcome.RECORDED,
        sessions.record(token, SECRET, TestJson.json(result("completed", true, JPEG))));

    SessionResult result = sessions.awaitResult(token, 5).orElseThrow();
    assertTrue(result.passed());
    assertEquals("completed", result.status());
    assertArrayEquals(JPEG, result.face().orElseThrow());
    assertTrue(result.reading().isEmpty());
    assertTrue(sleeps.isEmpty());
  }

  @Test
  void completedSessionsThatFailTheCheckDoNotPass() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(result("completed", false, JPEG)));

    SessionResult result = sessions.awaitResult(token, 5).orElseThrow();
    assertFalse(result.passed());
    assertTrue(result.face().isEmpty());
  }

  @Test
  void failedPresentationAttackCheckDoesNotPass() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(result("completed", true, false, "true", JPEG)));

    assertFalse(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  @Test
  void failedInjectionAttackCheckDoesNotPass() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(result("completed", true, true, "false", JPEG)));

    assertFalse(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  @Test
  void injectionAttackChecksThatDidNotRunDoNotPass() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(result("completed", true, true, "null", JPEG)));

    assertFalse(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  @Test
  void passedInjectionAttackCheckPasses() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(result("completed", true, true, "true", JPEG)));

    assertTrue(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  /**
   * A completed Liveness Plus result as the service sends it, whose overall verdict passes only if
   * both attack checks do. {@code injection} is the injection check's verdict as JSON, {@code
   * probability} its score, if any.
   */
  static JsonNode attackChecks(boolean presentationPassed, String injection, Double probability) {
    JsonNode body =
        TestJson.json(
            result(
                "completed",
                presentationPassed && "true".equals(injection),
                presentationPassed,
                injection,
                JPEG));
    if (probability != null) {
      body.withObject("/scan/processing_result").put("injection_attack_probability", probability);
    }
    return body;
  }

  @Test
  void onlyTheAdvisoryPolicyPassesAFaceCheckWithoutTheInjectionCheck() {
    // Passed, failed, failed scoring 0.0 as on the iPad mini of meta#15653, and not run.
    String[] injections = {"true", "false", "false", "null"};
    Double[] probabilities = {0.97, 0.31, 0.0, null};
    for (InjectionCheckPolicy policy : InjectionCheckPolicy.values()) {
      for (int i = 0; i < injections.length; i++) {
        for (boolean presentation : new boolean[] {true, false}) {
          String token = sessions.create(CASE_ID, SECRET, policy);
          sessions.record(
              token, SECRET, attackChecks(presentation, injections[i], probabilities[i]));

          boolean expected =
              presentation
                  && ("true".equals(injections[i]) || policy == InjectionCheckPolicy.ADVISORY);
          assertEquals(
              expected,
              sessions.awaitResult(token, 5).orElseThrow().passed(),
              "%s, IAD %s (%s), PAD %s"
                  .formatted(policy, injections[i], probabilities[i], presentation));
        }
      }
    }
  }

  @Test
  void anAdvisoryInjectionCheckStillNeedsThePresentationAttackCheck() {
    String token = sessions.create(CASE_ID, SECRET, InjectionCheckPolicy.ADVISORY);
    sessions.record(token, SECRET, TestJson.json(result("completed", false, false, "false", JPEG)));

    assertFalse(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  @Test
  void anAdvisoryInjectionCheckStillNeedsTheVerdictOfTheServiceWhenTheCheckPassed() {
    String token = sessions.create(CASE_ID, SECRET, InjectionCheckPolicy.ADVISORY);
    sessions.record(token, SECRET, TestJson.json(result("completed", false, true, "true", JPEG)));

    assertFalse(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  @Test
  void anAdvisoryInjectionCheckStillNeedsACompletedSessionWithItsImage() {
    String aborted = sessions.create(CASE_ID, SECRET, InjectionCheckPolicy.ADVISORY);
    sessions.record(aborted, SECRET, TestJson.json(result("aborted", false, true, "false", JPEG)));
    String imageless = sessions.create(CASE_ID, SECRET, InjectionCheckPolicy.ADVISORY);
    sessions.record(
        imageless, SECRET, TestJson.json(result("completed", false, true, "false", null)));

    assertFalse(sessions.awaitResult(aborted, 5).orElseThrow().passed());
    assertFalse(sessions.awaitResult(imageless, 5).orElseThrow().passed());
  }

  @Test
  void tokensRequireTheInjectionCheckUnlessCreatedWithAnotherPolicy() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, attackChecks(true, "false", 0.0));

    SessionResult result = sessions.awaitResult(token, 5).orElseThrow();
    assertFalse(result.passed());
    assertEquals(InjectionCheckPolicy.REQUIRED, result.injectionPolicy());
  }

  @Test
  void theResultSaysWhatTheInjectionCheckSaidAndUnderWhichPolicy() {
    String failed = sessions.create(CASE_ID, SECRET, InjectionCheckPolicy.ADVISORY);
    sessions.record(failed, SECRET, attackChecks(true, "false", 0.0));
    String skipped = sessions.create(CASE_ID, SECRET, InjectionCheckPolicy.ADVISORY);
    sessions.record(skipped, SECRET, attackChecks(true, "null", null));
    String invalid = sessions.create(CASE_ID, SECRET);
    sessions.record(invalid, SECRET, attackChecks(true, "0.0", 1.5));

    SessionResult advisory = sessions.awaitResult(failed, 5).orElseThrow();
    assertTrue(advisory.passed());
    assertEquals("false", advisory.injection());
    assertEquals("0.0000", advisory.injectionScore());
    assertEquals(InjectionCheckPolicy.ADVISORY, advisory.injectionPolicy());
    SessionResult notRun = sessions.awaitResult(skipped, 5).orElseThrow();
    assertEquals("missing", notRun.injection());
    assertEquals("missing", notRun.injectionScore());
    SessionResult unreadable = sessions.awaitResult(invalid, 5).orElseThrow();
    assertFalse(unreadable.passed());
    assertEquals("invalid", unreadable.injection());
    assertEquals("invalid", unreadable.injectionScore());
  }

  @Test
  void findsTheInjectionScoresOfAResultAndNoOtherNumber() {
    JsonNode processing =
        TestJson.json(
            """
            {"injection_attack_probability": 0.0, "presentation_attack_probability": 0.99,
             "injection": {"score": 0.25, "label": "camera"}, "deepfake_probability": 0.9}
            """);

    assertEquals(
        Map.of("injection.score", 0.25, "injection_attack_probability", 0.0),
        OnPremSessions.injectionScores(processing));
    assertEquals(Map.of(), OnPremSessions.injectionScores(TestJson.json("{}")));
  }

  @Test
  void missingPresentationAttackCheckDoesNotPass() {
    String token = sessions.create(CASE_ID, SECRET);
    JsonNode body = TestJson.json(result("completed", true, JPEG));
    body.withObject("/scan/processing_result").remove("presentation_attack_check_passed");
    sessions.record(token, SECRET, body);

    assertFalse(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  @Test
  void abortedSessionsDoNotPassEvenIfTheCheckDid() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(result("aborted", true, JPEG)));

    SessionResult result = sessions.awaitResult(token, 5).orElseThrow();
    assertFalse(result.passed());
    assertEquals("aborted", result.status());
  }

  @Test
  void passedResultsWithoutAnImageDoNotPass() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(result("completed", true, null)));

    assertFalse(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  @Test
  void aNewSessionReplacesAnEarlierFailure() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(result("aborted", false, null)));
    sessions.record(token, SECRET, TestJson.json(START));
    sessions.record(token, SECRET, TestJson.json(result("completed", true, JPEG)));

    assertTrue(sessions.awaitResult(token, 5).orElseThrow().passed());
  }

  @Test
  void rejectsCallbacksWithAWrongSecretOrToken() {
    String token = sessions.create(CASE_ID, SECRET);
    String body = result("completed", true, JPEG);

    assertEquals(RecordOutcome.UNAUTHORIZED, sessions.record(token, "wrong", TestJson.json(body)));
    assertEquals(
        RecordOutcome.UNAUTHORIZED, sessions.record("unknown", SECRET, TestJson.json(body)));
    assertEquals(Optional.empty(), sessions.awaitResult(token, 0));
  }

  @Test
  void rejectsCallbacksForAnotherCase() {
    String token = sessions.create(CASE_ID, SECRET);
    String body = result("completed", true, JPEG).replace("proc-1", "proc-2");

    assertEquals(RecordOutcome.UNAUTHORIZED, sessions.record(token, SECRET, TestJson.json(body)));
  }

  @Test
  void ignoresDebugResults() {
    String token = sessions.create(CASE_ID, SECRET);

    assertEquals(
        RecordOutcome.IGNORED,
        sessions.record(
            token,
            SECRET,
            TestJson.json("{\"message_type\": \"result_debug\", \"status\": \"completed\"}")));
    assertEquals(Optional.empty(), sessions.awaitResult(token, 0));
  }

  @Test
  void rejectsMalformedCallbacks() {
    String token = sessions.create(CASE_ID, SECRET);

    assertEquals(RecordOutcome.INVALID, sessions.record(token, SECRET, null));
    assertEquals(
        RecordOutcome.INVALID,
        sessions.record(
            token, SECRET, TestJson.json("{\"message_type\": \"result\", \"status\": 1}")));
    JsonNode badImage = TestJson.json(result("completed", true, JPEG));
    badImage.withObject("/scan/processing_result").put("image", "not base64!");
    assertEquals(RecordOutcome.INVALID, sessions.record(token, SECRET, badImage));
  }

  @Test
  void waitsForTheResultUntilTheTimeout() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.record(token, SECRET, TestJson.json(START));

    assertEquals(Optional.empty(), sessions.awaitResult(token, 2));
    assertEquals(
        2000L / OnPremSessions.POLL_INTERVAL_MS,
        sleeps.size(),
        "polls every " + OnPremSessions.POLL_INTERVAL_MS + " ms");
  }

  @Test
  void stopsWaitingOnceTheResultArrives() {
    String token = sessions.create(CASE_ID, SECRET);
    OnPremSessions arriving =
        new OnPremSessions(
            OnPremService.LIVENESS,
            store,
            millis -> {
              sleeps.add(millis);
              if (sleeps.size() == 2) {
                new OnPremSessions(OnPremService.LIVENESS, store, ignored -> {})
                    .record(token, SECRET, TestJson.json(result("completed", true, JPEG)));
              }
            });

    assertTrue(arriving.awaitResult(token, 10).orElseThrow().passed());
    assertEquals(2, sleeps.size());
  }

  @Test
  void discardedTokensCanNoLongerBeUsed() {
    String token = sessions.create(CASE_ID, SECRET);
    sessions.discard(token);

    assertFalse(sessions.verify(token, CASE_ID, SECRET));
    assertEquals(RecordOutcome.UNAUTHORIZED, sessions.record(token, SECRET, TestJson.json(START)));
    sessions.discard(null);
  }

  /** Result callback of an OCR session that read the passport and its portrait. */
  static String ocrResult(String status, String readStatus, byte[] face) {
    JsonNode body = TestJson.json(OcrResultsTest.PASSPORT_RESPONSE);
    ((ObjectNode) body).put("message_type", "result").put("status", status);
    ((ObjectNode) body).putObject("onprem_params").put("case_id", CASE_ID);
    ObjectNode result = body.withObject("/front/processing_result");
    result.put("status", readStatus);
    if (face == null) {
      result.withObject("/images").remove("face_image");
    } else {
      result.withObject("/images").put("face_image", Base64.getEncoder().encodeToString(face));
    }
    return body.toString();
  }

  private final OnPremSessions ocr = new OnPremSessions(OnPremService.OCR, store, sleeps::add);

  @Test
  void recordsTheReadingAndThePortraitOfAnOcrSession() {
    String token = ocr.create(CASE_ID, SECRET);
    assertTrue(ocr.verify(token, CASE_ID, SECRET));
    ocr.record(token, SECRET, TestJson.json(ocrResult("completed", "success", JPEG)));

    SessionResult result = ocr.awaitResult(token, 5).orElseThrow();
    assertTrue(result.passed());
    assertArrayEquals(JPEG, result.face().orElseThrow());
    assertArrayEquals(
        "frame".getBytes(java.nio.charset.StandardCharsets.US_ASCII),
        result.document().orElseThrow());
    JsonNode reading = result.reading().orElseThrow();
    assertEquals("P1234567A", reading.at("/ocr/document_number").asText());
    assertTrue(reading.at("/authentications/expiry_date_valid").asBoolean());
    assertEquals(Map.of("front", "success"), result.sides());
  }

  @Test
  void ocrSessionsWithoutTheDocumentPhotoDoNotPass() {
    String token = ocr.create(CASE_ID, SECRET);
    JsonNode body = TestJson.json(ocrResult("completed", "success", JPEG));
    body.withObject("/front/processing_result/images").remove("input_image");
    ocr.record(token, SECRET, body);

    SessionResult result = ocr.awaitResult(token, 5).orElseThrow();
    assertFalse(result.passed());
    assertTrue(result.document().isEmpty());
  }

  @Test
  void ocrSessionsThatCouldNotReadTheDocumentDoNotPass() {
    String token = ocr.create(CASE_ID, SECRET);
    ocr.record(token, SECRET, TestJson.json(ocrResult("completed", "card_not_detected", JPEG)));

    SessionResult result = ocr.awaitResult(token, 5).orElseThrow();
    assertFalse(result.passed());
    assertTrue(result.reading().isEmpty());
    assertEquals(Map.of("front", "card_not_detected"), result.sides());
  }

  @Test
  void ocrSessionsWithoutAPortraitOrNotCompletedDoNotPass() {
    String token = ocr.create(CASE_ID, SECRET);
    ocr.record(token, SECRET, TestJson.json(ocrResult("completed", "success", null)));
    assertFalse(ocr.awaitResult(token, 5).orElseThrow().passed());

    ocr.record(token, SECRET, TestJson.json(ocrResult("expired", "success", JPEG)));
    SessionResult expired = ocr.awaitResult(token, 5).orElseThrow();
    assertFalse(expired.passed());
    assertEquals("expired", expired.status());
  }

  @Test
  void tokensBelongToTheirService() {
    String token = ocr.create(CASE_ID, SECRET);

    assertFalse(sessions.verify(token, CASE_ID, SECRET));
    assertEquals(
        RecordOutcome.UNAUTHORIZED,
        sessions.record(token, SECRET, TestJson.json(result("completed", true, JPEG))));
  }

  @Test
  void namesTheLivenessVerdictsThatFailedAndNothingElse() {
    // The iPad mini of meta#15653: PAD passed, IAD scored 0.0.
    assertEquals(
        List.of("liveness", "IAD", "image"),
        OnPremSessions.failedLivenessChecks(
            "completed", TestJson.json(result("completed", false, true, "false", null))));
    assertEquals(
        List.of("PAD"),
        OnPremSessions.failedLivenessChecks(
            "completed", TestJson.json(result("completed", true, false, "true", JPEG))));
    assertEquals(
        List.of(),
        OnPremSessions.failedLivenessChecks(
            "completed", TestJson.json(result("completed", true, JPEG))));
    assertEquals(
        List.of("status", "liveness", "PAD", "IAD", "image"),
        OnPremSessions.failedLivenessChecks("failed", TestJson.json("{}")));
  }
}
