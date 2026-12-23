// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.otl;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.Mockito.doAnswer;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import java.util.HashMap;
import java.util.Map;
import org.junit.jupiter.api.Test;
import org.keycloak.models.Constants;
import org.keycloak.models.DefaultActionTokenKey;
import org.keycloak.services.managers.AuthenticationManager;
import org.keycloak.sessions.AuthenticationSessionModel;

class OTLActionTokenHandlerTest {

  @Test
  void deselectUser_resetsTheSessionButKeepsTheTokensNotes() {
    Map<String, String> tokenNotes =
        Map.of(
            AuthenticationManager.INVALIDATE_ACTION_TOKEN, "token-key",
            DefaultActionTokenKey.ACTION_TOKEN_USER_ID, "user-id",
            Constants.KEY, "token");
    Map<String, String> notes = new HashMap<>(tokenNotes);
    notes.put("progress", "of the flow");
    AuthenticationSessionModel authSession = mock(AuthenticationSessionModel.class);
    when(authSession.getAuthNote(anyString())).thenAnswer(i -> notes.get(i.<String>getArgument(0)));
    doAnswer(i -> notes.put(i.getArgument(0), i.getArgument(1)))
        .when(authSession)
        .setAuthNote(anyString(), anyString());
    doAnswer(
            i -> {
              notes.clear();
              return null;
            })
        .when(authSession)
        .resetAuthentication();

    OTLActionTokenHandler.deselectUser(authSession);

    assertEquals(tokenNotes, notes);
    // Since Keycloak 26.8.3 this throws once a user is selected.
    verify(authSession, never()).setAuthenticatedUser(any());
  }
}
