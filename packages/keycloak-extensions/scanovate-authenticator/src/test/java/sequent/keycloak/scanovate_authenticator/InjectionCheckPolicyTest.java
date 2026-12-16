// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import java.util.Map;
import org.junit.jupiter.api.Test;
import org.keycloak.models.RealmModel;
import sequent.keycloak.authenticator.diagnostics.ScanovateDiagnostics;

class InjectionCheckPolicyTest {
  @Test
  void anAbsentPolicyRequiresTheCheck() {
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.parse(null));
  }

  @Test
  void anEmptyPolicyRequiresTheCheck() {
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.parse(""));
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.parse("  "));
  }

  @Test
  void anUnknownPolicyRequiresTheCheck() {
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.parse("OPTIONAL"));
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.parse("off"));
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.parse("ADVISORY,REQUIRED"));
  }

  @Test
  void policiesAreReadInAnyCase() {
    assertEquals(InjectionCheckPolicy.ADVISORY, InjectionCheckPolicy.parse("ADVISORY"));
    assertEquals(InjectionCheckPolicy.ADVISORY, InjectionCheckPolicy.parse("advisory"));
    assertEquals(InjectionCheckPolicy.ADVISORY, InjectionCheckPolicy.parse(" Advisory "));
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.parse("required"));
  }

  @Test
  void theRealmAttributeSetsThePolicy() {
    RealmModel realm = mock(RealmModel.class);
    when(realm.getAttribute(InjectionCheckPolicy.REALM_ATTRIBUTE)).thenReturn("advisory");

    assertEquals(InjectionCheckPolicy.ADVISORY, InjectionCheckPolicy.of(realm));
  }

  @Test
  void aRealmWithoutTheAttributeRequiresTheCheck() {
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.of(mock(RealmModel.class)));
    assertEquals(InjectionCheckPolicy.REQUIRED, InjectionCheckPolicy.of(null));
  }

  @Test
  void everyPolicyIsAnAllowedDiagnostic() {
    for (InjectionCheckPolicy policy : InjectionCheckPolicy.values()) {
      Map<String, String> detail = Map.of("scanovate_injection_policy", policy.value());
      assertEquals(detail, ScanovateDiagnostics.filter(detail));
    }
  }
}
