// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.nio.charset.StandardCharsets;
import java.util.Base64;
import java.util.Map;
import java.util.Optional;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import sequent.keycloak.scanovate_authenticator.VizOcrClient.Outcome;
import sequent.keycloak.scanovate_authenticator.VizOcrClient.Result;
import sequent.keycloak.scanovate_authenticator.VizOcrClient.Tier;

/** Synthetic values only: no real document data. */
class VizOcrClientTest {
  private static final ObjectMapper MAPPER = new ObjectMapper();
  private static final byte[] PHOTO = "synthetic-photo".getBytes(StandardCharsets.US_ASCII);
  private static final String DOCUMENT_TYPE = "philippinePassport";

  private VizOcrStub stub;
  private JsonNode reading;

  @BeforeEach
  void setUp() throws Exception {
    stub = new VizOcrStub();
    reading =
        MAPPER.readTree(
            """
            {"ocr": {"last_name_english": "TESTER", "first_name_english": "SAMPLE",
                     "date_of_birth": "1990-01-31", "document_number": "X0000000A"},
             "authentications": {}}
            """);
  }

  @AfterEach
  void tearDown() {
    stub.close();
  }

  @Test
  void tierAWithAMiddleName() throws Exception {
    stub.answer(200, VizOcrStub.middleName("A", "PEÑA", "PENA"));

    Result result = stub.client(2000).read(PHOTO, reading, DOCUMENT_TYPE);

    assertEquals(Tier.A, result.tier());
    assertEquals(Outcome.READ, result.outcome());
    assertTrue(result.usable());
    assertEquals(Optional.of(true), result.present());
    assertEquals(Optional.of("PEÑA"), result.value());
    assertEquals(Optional.of("PENA"), result.folded());
    assertEquals(Map.of("surname", 0, "given_names", 0), result.distances());
    assertEquals(Optional.of(527L), result.serviceMs());

    assertEquals(1, stub.requests().size());
    JsonNode request = MAPPER.readTree(stub.requests().get(0));
    assertEquals(DOCUMENT_TYPE, request.path("document_type").asText());
    assertEquals(Base64.getEncoder().encodeToString(PHOTO), request.path("image").asText());
    assertEquals("TESTER", request.path("expect").path("surname").asText());
    assertEquals("SAMPLE", request.path("expect").path("given_names").asText());
    assertEquals("900131", request.path("expect").path("date_of_birth").asText());
    assertEquals("X0000000A", request.path("expect").path("document_number").asText());
    assertEquals("middle_name", request.path("fields").get(0).asText());
  }

  @Test
  void tierAWithoutAMiddleName() {
    stub.answer(200, VizOcrStub.noMiddleName());

    Result result = stub.client(2000).read(PHOTO, reading, DOCUMENT_TYPE);

    assertEquals(Tier.A, result.tier());
    assertTrue(result.usable());
    assertEquals(Optional.of(false), result.present());
    assertEquals(Optional.of(""), result.value());
  }

  @Test
  void tierB() {
    stub.answer(200, VizOcrStub.middleName("B", "SAMPLEMID", "SAMPLEMID"));

    Result result = stub.client(2000).read(PHOTO, reading, DOCUMENT_TYPE);

    assertEquals(Tier.B, result.tier());
    assertTrue(result.usable());
    assertEquals(Optional.of("SAMPLEMID"), result.value());
    assertEquals(1, result.distances().get("given_names"));
  }

  @Test
  void uncertainPresenceIsTierC() {
    stub.answer(
        200,
        """
        {"tier":"C","reasons":["not_applicable"],
         "fields":{"middle_name":{"value":null,"present":null,"confidence":0.0}}}
        """);

    Result result = stub.client(2000).read(PHOTO, reading, DOCUMENT_TYPE);

    assertEquals(Tier.C, result.tier());
    assertFalse(result.usable());
    assertEquals(Optional.of("not_applicable"), result.reason());
  }

  @Test
  void aTierWithoutAnAnswerIsTierC() {
    stub.answer(200, "{\"tier\":\"A\",\"fields\":{\"middle_name\":{\"present\":null}}}");

    Result result = stub.client(2000).read(PHOTO, reading, DOCUMENT_TYPE);

    assertEquals(Tier.C, result.tier());
    assertFalse(result.usable());
  }

  @Test
  void timeoutIsTierC() {
    stub.answer(200, VizOcrStub.middleName("A", "SAMPLEMID", "SAMPLEMID")).delay(2000);

    long start = System.nanoTime();
    Result result = stub.client(300).read(PHOTO, reading, DOCUMENT_TYPE);
    long waitedMs = (System.nanoTime() - start) / 1_000_000;

    assertEquals(Tier.C, result.tier());
    assertEquals(Outcome.TIMEOUT, result.outcome());
    assertFalse(result.usable());
    assertTrue(waitedMs < 1500, "waited " + waitedMs + " ms");
  }

  @Test
  void serverErrorIsTierC() {
    stub.answer(500, VizOcrStub.middleName("A", "SAMPLEMID", "SAMPLEMID"));

    Result result = stub.client(2000).read(PHOTO, reading, DOCUMENT_TYPE);

    assertEquals(Tier.C, result.tier());
    assertEquals(Outcome.HTTP_ERROR, result.outcome());
    assertFalse(result.usable());
  }

  @Test
  void garbageIsTierC() {
    stub.answer(200, "<html>not json");

    Result result = stub.client(2000).read(PHOTO, reading, DOCUMENT_TYPE);

    assertEquals(Tier.C, result.tier());
    assertEquals(Outcome.INVALID_RESPONSE, result.outcome());
    assertFalse(result.usable());
  }

  @Test
  void unreachableServiceIsTierC() {
    String url = stub.url();
    stub.close();

    Result result =
        new VizOcrClient(true, url, java.time.Duration.ofMillis(1000))
            .read(PHOTO, reading, DOCUMENT_TYPE);

    assertEquals(Tier.C, result.tier());
    assertFalse(result.usable());
  }

  @Test
  void disabledMakesNoCall() {
    stub.answer(200, VizOcrStub.middleName("A", "SAMPLEMID", "SAMPLEMID"));
    VizOcrClient client =
        VizOcrClient.fromEnv(
            Map.of(VizOcrClient.ENABLED_ENV, "false", VizOcrClient.URL_ENV, stub.url())::get);

    Result result = client.read(PHOTO, reading, DOCUMENT_TYPE);

    assertFalse(client.enabled());
    assertEquals(Tier.C, result.tier());
    assertEquals(Outcome.DISABLED, result.outcome());
    assertTrue(stub.requests().isEmpty());
  }

  @Test
  void environmentDefaults() {
    VizOcrClient client = VizOcrClient.fromEnv(name -> null);

    assertTrue(client.enabled());
  }

  @Test
  void mrzDates() {
    assertEquals("900131", VizOcrClient.mrzDate("1990-01-31"));
    assertEquals("050102", VizOcrClient.mrzDate("050102"));
    assertEquals(null, VizOcrClient.mrzDate("31/01/1990"));
  }
}
