// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator;

import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import java.net.URI;
import java.util.Map;
import java.util.Properties;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakUriInfo;
import org.keycloak.theme.Theme;
import org.keycloak.theme.freemarker.FreeMarkerProvider;

/**
 * The realm's email theme for a mocked session: subjects come from {@code messages}, and each
 * template renders as its name followed by the values of {@code attributeNames}.
 */
final class FakeEmailTheme {
  private FakeEmailTheme() {}

  static void install(
      KeycloakSession session, Map<String, String> messages, String... attributeNames)
      throws Exception {
    Theme theme = mock(Theme.class);
    when(session.theme().getTheme(Theme.Type.EMAIL)).thenReturn(theme);
    Properties properties = new Properties();
    properties.putAll(messages);
    when(theme.getEnhancedMessages(any(), any())).thenReturn(properties);
    when(theme.getProperties()).thenReturn(new Properties());
    KeycloakUriInfo uri = mock(KeycloakUriInfo.class);
    when(uri.getBaseUri()).thenReturn(URI.create("https://auth.example.test/"));
    when(session.getContext().getUri()).thenReturn(uri);
    FreeMarkerProvider freeMarker = mock(FreeMarkerProvider.class);
    when(session.getProvider(FreeMarkerProvider.class)).thenReturn(freeMarker);
    when(freeMarker.processTemplate(any(), anyString(), eq(theme)))
        .thenAnswer(
            invocation -> {
              Map<?, ?> attributes = invocation.getArgument(0);
              StringBuilder rendered = new StringBuilder(invocation.<String>getArgument(1));
              for (String name : attributeNames) {
                rendered.append(' ').append(attributes.get(name));
              }
              return rendered.toString();
            });
  }
}
