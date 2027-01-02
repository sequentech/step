// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.protocol.oidc.mappers;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.Mockito.doReturn;
import static org.mockito.Mockito.doThrow;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.spy;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import com.fasterxml.jackson.databind.ObjectMapper;
import java.io.IOException;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.models.ProtocolMapperModel;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserSessionModel;
import org.keycloak.representations.IDToken;

class AuthorizedElectionsUserAttributeMapperTest {

  private static final String AUTHORIZED_ELECTIONS = "authorized-election-ids";
  private static final String TENANT_ID = "tenant-id";
  private static final String EVENT_ID = "event-id";
  private static final Map<String, String> ELECTIONS =
      Map.of("external-1", "election-1", "external-2", "election-2", "external-3", "election-3");

  private AuthorizedElectionsUserAttributeMapper mapper;
  private ProtocolMapperModel mappingModel;
  private UserSessionModel userSession;
  private final Map<String, List<String>> attributes = new HashMap<>();

  @BeforeEach
  void setUp() throws Exception {
    mapper = spy(new AuthorizedElectionsUserAttributeMapper());
    doReturn(ELECTIONS).when(mapper).getAllElectionsFromElectionEvent(EVENT_ID, TENANT_ID);
    doReturn(withoutParents(Map.of("area-1", List.of("election-1", "election-2"))))
        .when(mapper)
        .getAreaElections(EVENT_ID, TENANT_ID);

    UserModel user = mock(UserModel.class);
    when(user.getAttributeStream(anyString()))
        .thenAnswer(
            invocation -> attributes.getOrDefault(invocation.getArgument(0), List.of()).stream());
    RealmModel realm = mock(RealmModel.class);
    when(realm.getName()).thenReturn("tenant-" + TENANT_ID + "-event-" + EVENT_ID);
    userSession = mock(UserSessionModel.class);
    when(userSession.getUser()).thenReturn(user);
    when(userSession.getRealm()).thenReturn(realm);

    mappingModel =
        AuthorizedElectionsUserAttributeMapper.createClaimMapper(
            "Authorized elections",
            AUTHORIZED_ELECTIONS,
            AUTHORIZED_ELECTIONS,
            "String",
            true,
            true,
            true,
            true);
    mappingModel.setId("authorized-elections-mapper");
    mappingModel.getConfig().put("use.array.attrs", "true");
  }

  @Test
  void setClaim_usesCanonicalAreaAttributeWhenExplicitAssignmentsAreAbsent() throws Exception {
    attributes.put("area-id", List.of("area-1"));
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    assertEquals(
        List.of("election-1", "election-2"), token.getOtherClaims().get(AUTHORIZED_ELECTIONS));
    assertEquals(
        EVENT_ID,
        ((Map<?, ?>)
                token.getOtherClaims().get(AuthorizedElectionsUserAttributeMapper.HASURA_CLAIMS))
            .get(AuthorizedElectionsUserAttributeMapper.HASURA_ELECTION_EVENT_ID));
  }

  /**
   * meta#15602: enrollment binds a voter to an area only (it writes no election assignment), and
   * the Post's area holds both its official and its TEST election, so the enrolled voter's token
   * names both.
   */
  @Test
  void setClaim_enrolledVoterOfAPostAreaGetsItsOfficialAndTestElections() throws Exception {
    doReturn(
            withoutParents(
                Map.of(
                    "bangkok-area", List.of("bangkok", "bangkok-test"),
                    "canberra-area", List.of("canberra", "canberra-test"))))
        .when(mapper)
        .getAreaElections(EVENT_ID, TENANT_ID);
    doReturn(
            Map.of(
                "bangkok:ext", "bangkok",
                "bangkok:test:ext", "bangkok-test",
                "canberra:ext", "canberra",
                "canberra:test:ext", "canberra-test"))
        .when(mapper)
        .getAllElectionsFromElectionEvent(EVENT_ID, TENANT_ID);
    // What enrollment leaves on the voter: the area and the verification, no elections.
    attributes.put("area-id", List.of("bangkok-area"));
    attributes.put("embassy", List.of("BANGKOK PE"));
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    @SuppressWarnings("unchecked")
    List<String> elections = (List<String>) token.getOtherClaims().get(AUTHORIZED_ELECTIONS);
    assertEquals(List.of("bangkok", "bangkok-test"), elections.stream().sorted().toList());
  }

  /**
   * meta#15784: an election assignment holding only blank values assigns nothing, the same as a
   * missing one, so the voter's area decides.
   */
  @Test
  void setClaim_blankElectionAssignmentsLeaveItToTheArea() throws Exception {
    attributes.put("area-id", List.of("area-1"));
    for (List<String> blank : List.of(List.of(""), List.of(" "), List.of("", "\t "))) {
      attributes.put(AUTHORIZED_ELECTIONS, blank);
      IDToken token = new IDToken();

      mapper.setClaim(token, mappingModel, userSession);

      assertEquals(
          List.of("election-1", "election-2"),
          token.getOtherClaims().get(AUTHORIZED_ELECTIONS),
          "assignment " + quoted(blank));
    }
  }

  @Test
  void setClaim_blankValuesBesideAnExplicitAssignmentAreIgnored() throws Exception {
    attributes.put("area-id", List.of("area-1"));
    attributes.put(AUTHORIZED_ELECTIONS, List.of("", "external-3", " "));
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    assertEquals(List.of("election-3"), token.getOtherClaims().get(AUTHORIZED_ELECTIONS));
    verify(mapper, never()).getAreaElections(anyString(), anyString());
  }

  @Test
  void setClaim_aBlankAreaCountsAsNoArea() throws Exception {
    attributes.put("area-id", List.of(" "));
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    assertAllElections(token);
    verify(mapper, never()).getAreaElections(anyString(), anyString());
  }

  /**
   * meta#15784, the ERT event's shape: four Post areas, each linked to its Post's election and that
   * election's TEST twin, and two voters per area that carry the area and no election of their own.
   * Every one of them gets both elections of its Post and nothing else.
   */
  @Test
  void setClaim_ertVotersGetBothElectionsOfTheirPost() throws Exception {
    List<String> posts = List.of("bangkok", "canberra", "riyadh", "tokyo");
    Map<String, List<String>> electionsByArea = new HashMap<>();
    Map<String, String> electionsByExternalId = new HashMap<>();
    for (String post : posts) {
      electionsByArea.put(post + "-area", List.of(post, post + "-test"));
      electionsByExternalId.put(post + ":e1", post);
      electionsByExternalId.put(post + ":e1:test", post + "-test");
    }
    doReturn(withoutParents(electionsByArea)).when(mapper).getAreaElections(EVENT_ID, TENANT_ID);
    doReturn(electionsByExternalId)
        .when(mapper)
        .getAllElectionsFromElectionEvent(EVENT_ID, TENANT_ID);

    for (String post : posts) {
      // A voter whose blank cell left no attribute, and one that holds the blank value.
      for (List<String> noElections : List.of(List.<String>of(), List.of(""))) {
        attributes.clear();
        attributes.put("area-id", List.of(post + "-area"));
        if (!noElections.isEmpty()) {
          attributes.put(AUTHORIZED_ELECTIONS, noElections);
        }
        IDToken token = new IDToken();

        mapper.setClaim(token, mappingModel, userSession);

        @SuppressWarnings("unchecked")
        List<String> elections = (List<String>) token.getOtherClaims().get(AUTHORIZED_ELECTIONS);
        assertEquals(
            List.of(post, post + "-test"),
            elections.stream().sorted().toList(),
            post + " voter with " + quoted(noElections));
      }
    }
  }

  @Test
  void setClaim_formatsAreaElectionsAsPostgresArrayWhenConfigured() throws Exception {
    attributes.put("area-id", List.of("area-1"));
    mappingModel.getConfig().put("use.array.attrs", "false");
    mappingModel.getConfig().put("multivalued", "false");
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    assertEquals(
        "{\"election-1\", \"election-2\"}", token.getOtherClaims().get(AUTHORIZED_ELECTIONS));
  }

  @Test
  void setClaim_explicitExternalIdsTakePrecedenceOverArea() throws Exception {
    attributes.put("area-id", List.of("area-1"));
    attributes.put(AUTHORIZED_ELECTIONS, List.of("external-3", "unknown-external-id"));
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    assertEquals(List.of("election-3"), token.getOtherClaims().get(AUTHORIZED_ELECTIONS));
    verify(mapper, never()).getAreaElections(anyString(), anyString());
  }

  @Test
  void setClaim_preservesAllElectionsFallbackWhenAreaIsAbsent() throws Exception {
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    assertAllElections(token);
    verify(mapper, never()).getAreaElections(anyString(), anyString());
  }

  @Test
  void setClaim_authorizesNoElectionsWhenAreaIsUnknown() throws Exception {
    attributes.put("area-id", List.of("unknown-area"));
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    assertNoElections(token);
    verify(mapper).getAreaElections(EVENT_ID, TENANT_ID);
  }

  @Test
  void setClaim_authorizesNoElectionsWhenAreaLookupFails() throws Exception {
    attributes.put("area-id", List.of("area-1"));
    doThrow(new IOException("Synthetic lookup failure"))
        .when(mapper)
        .getAreaElections(EVENT_ID, TENANT_ID);
    IDToken token = new IDToken();

    mapper.setClaim(token, mappingModel, userSession);

    assertNoElections(token);
    verify(mapper).getAreaElections(EVENT_ID, TENANT_ID);
  }

  private static List<String> quoted(List<String> values) {
    return values.stream().map(value -> "\"" + value + "\"").toList();
  }

  private static AuthorizedElectionsUserAttributeMapper.AreaElections withoutParents(
      Map<String, List<String>> electionsByArea) {
    return new AuthorizedElectionsUserAttributeMapper.AreaElections(electionsByArea, Map.of());
  }

  /** Keycloak leaves an empty list claim out of the token. */
  private static void assertNoElections(IDToken token) {
    assertEquals(List.of(), token.getOtherClaims().getOrDefault(AUTHORIZED_ELECTIONS, List.of()));
  }

  private static void assertAllElections(IDToken token) {
    assertEquals(
        Set.of("election-1", "election-2", "election-3"),
        Set.copyOf((List<?>) token.getOtherClaims().get(AUTHORIZED_ELECTIONS)));
  }

  @Test
  void putElectionEventIdClaim_addsHasuraElectionEventId() {
    IDToken token = new IDToken();

    AuthorizedElectionsUserAttributeMapper.putElectionEventIdClaim(token, "150017");

    Map<?, ?> hasuraClaims =
        (Map<?, ?>)
            token.getOtherClaims().get(AuthorizedElectionsUserAttributeMapper.HASURA_CLAIMS);
    assertEquals("150017", hasuraClaims.get("x-hasura-election-event-id"));
  }

  @Test
  void putElectionEventIdClaim_preservesExistingHasuraClaims() {
    IDToken token = new IDToken();
    Map<String, Object> existingClaims = new HashMap<>();
    existingClaims.put("authorized-election-ids", List.of("election-1"));
    token
        .getOtherClaims()
        .put(AuthorizedElectionsUserAttributeMapper.HASURA_CLAIMS, existingClaims);

    AuthorizedElectionsUserAttributeMapper.putElectionEventIdClaim(token, "150017");

    Map<?, ?> hasuraClaims =
        (Map<?, ?>)
            token.getOtherClaims().get(AuthorizedElectionsUserAttributeMapper.HASURA_CLAIMS);
    assertEquals(List.of("election-1"), hasuraClaims.get("authorized-election-ids"));
    assertEquals("150017", hasuraClaims.get("x-hasura-election-event-id"));
  }

  private static final AuthorizedElectionsUserAttributeMapper.AreaElections TREE =
      new AuthorizedElectionsUserAttributeMapper.AreaElections(
          Map.of(
              "country", List.of("national"),
              "region", List.of("regional"),
              "city", List.of("municipal"),
              "other-city", List.of("other-municipal")),
          Map.of("region", "country", "city", "region", "other-city", "region"));

  @Test
  void electionsForArea_includesTheElectionsOfParentAreas() {
    assertEquals(
        List.of("municipal", "regional", "national"),
        AuthorizedElectionsUserAttributeMapper.electionsForArea("city", TREE));
  }

  @Test
  void electionsForArea_excludesSiblingAreas() {
    assertEquals(
        List.of("other-municipal", "regional", "national"),
        AuthorizedElectionsUserAttributeMapper.electionsForArea("other-city", TREE));
  }

  @Test
  void electionsForArea_isEmptyForAnUnknownArea() {
    assertEquals(
        List.of(), AuthorizedElectionsUserAttributeMapper.electionsForArea("unknown", TREE));
  }

  @Test
  void electionsForArea_stopsOnACycle() {
    var cyclic =
        new AuthorizedElectionsUserAttributeMapper.AreaElections(
            Map.of("a", List.of("e1"), "b", List.of("e2")), Map.of("a", "b", "b", "a"));
    assertEquals(
        List.of("e1", "e2"), AuthorizedElectionsUserAttributeMapper.electionsForArea("a", cyclic));
  }

  @Test
  void parseAreaElections_readsElectionsAndParents() throws IOException {
    var parsed =
        AuthorizedElectionsUserAttributeMapper.parseAreaElections(
            new ObjectMapper()
                .readTree(
                    """
                    {"data": {
                      "sequent_backend_area_contest": [
                        {"area_id": "city", "contest": {"election_id": "municipal"}}
                      ],
                      "sequent_backend_area": [
                        {"id": "city", "parent_id": "region"},
                        {"id": "region", "parent_id": null}
                      ]}}
                    """));
    assertEquals(Map.of("city", List.of("municipal")), parsed.electionsByArea());
    assertEquals(Map.of("city", "region"), parsed.parentByArea());
  }

  @Test
  void parseAreaElections_failsOnGraphqlErrors() {
    assertThrows(
        IOException.class,
        () ->
            AuthorizedElectionsUserAttributeMapper.parseAreaElections(
                new ObjectMapper().readTree("{\"errors\": [{\"message\": \"denied\"}]}")));
  }
}
