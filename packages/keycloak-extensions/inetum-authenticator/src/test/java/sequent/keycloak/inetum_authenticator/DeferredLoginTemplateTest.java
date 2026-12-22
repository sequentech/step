// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.inetum_authenticator;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

import freemarker.cache.FileTemplateLoader;
import freemarker.cache.MultiTemplateLoader;
import freemarker.cache.StringTemplateLoader;
import freemarker.cache.TemplateLoader;
import freemarker.core.HTMLOutputFormat;
import freemarker.template.Configuration;
import freemarker.template.TemplateMethodModelEx;
import java.io.File;
import java.io.StringWriter;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import org.keycloak.authentication.FormContext;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.representations.userprofile.config.UPAttribute;
import org.keycloak.representations.userprofile.config.UPConfig;
import org.keycloak.userprofile.UserProfileProvider;
import org.mockito.ArgumentCaptor;

/** Use the real v9 register form and form action, without a live tenant, identity or OTP. */
class DeferredLoginTemplateTest {
  @Test
  void legacyExecutionStillRendersLookupFieldsWithProtectedProfileMetadata() throws Exception {
    var imported = new AuthenticatorConfigModel();
    imported.setConfig(
        Map.of(
            "form-mode",
            "LOGIN",
            "password-required",
            "false",
            "search-attributes",
            "dateOfBirth,ssn4,firstName,lastName"));
    var profile = new UPConfig();
    var first = new UPAttribute();
    first.setName("firstName");
    var last = new UPAttribute();
    last.setName("lastName");
    profile.setAttributes(List.of(first, last));
    var provider = mock(UserProfileProvider.class);
    when(provider.getConfiguration()).thenReturn(profile);
    var session = mock(KeycloakSession.class);
    when(session.getProvider(UserProfileProvider.class)).thenReturn(provider);
    var context = mock(FormContext.class);
    when(context.getSession()).thenReturn(session);
    when(context.getAuthenticatorConfig()).thenReturn(imported);
    var form = mock(LoginFormsProvider.class);
    new DeferredRegistrationUserCreation().buildPage(context, form);
    var names = ArgumentCaptor.forClass(Object.class);
    verify(form).setAttribute(eq("lookupOnlyNameFields"), names.capture());
    assertEquals(List.of("firstName", "lastName"), names.getValue());

    var cfg = new Configuration(Configuration.VERSION_2_3_32);
    cfg.setOutputFormat(HTMLOutputFormat.INSTANCE);
    var layout = new StringTemplateLoader();
    layout.putTemplate(
        "template.ftl",
        "<#macro registrationLayout displayMessage displayRequiredFields><#nested"
            + " 'form'></#macro>");
    layout.putTemplate("intl-tel-input.ftl", "");
    layout.putTemplate("register-commons.ftl", "<#macro termsAcceptance></#macro>");
    cfg.setTemplateLoader(
        new MultiTemplateLoader(
            new TemplateLoader[] {
              layout,
              new FileTemplateLoader(
                  new File("../sequent-theme/src/main/resources/theme/sequent.admin-portal/login"))
            }));
    Map<String, Object> data = new HashMap<>();
    data.put("formMode", "LOGIN");
    data.put("lookupOnlyNameFields", names.getValue());
    data.put("properties", Map.of());
    data.put("passwordRequired", false);
    data.put(
        "url",
        Map.of(
            "registrationAction", "/register", "resourcesPath", "/assets", "loginUrl", "/login"));
    data.put(
        "messagesPerField",
        Map.of(
            "exists",
            (TemplateMethodModelEx) a -> false,
            "existsError",
            (TemplateMethodModelEx) a -> false));
    data.put("msg", (TemplateMethodModelEx) a -> a.get(0).toString());
    data.put("advancedMsg", data.get("msg"));
    data.put("kcSanitize", data.get("msg"));
    data.put("realm", Map.of("registrationEmailAsUsername", false));
    data.put("register", Map.of("formData", Map.of("firstName", "typed")));
    var fields = List.of(attr("firstName", true), attr("dateOfBirth", false), attr("ssn4", false));
    data.put("profile", Map.of("attributes", fields, "html5DataAnnotations", Map.of()));
    StringWriter out = new StringWriter();
    cfg.getTemplate("register.ftl").process(data, out);
    String html = out.toString();
    for (String name : List.of("firstName", "lastName", "dateOfBirth", "ssn4")) {
      assertEquals(1, html.split("id=\"" + name + "\"", -1).length - 1, name);
    }
    assertTrue(html.contains("value=\"typed\""));
    assertFalse(html.contains("stored-roster-name"));

    last.setAnnotations(Map.of("hidden", "true"));
    var hiddenForm = mock(LoginFormsProvider.class);
    new DeferredRegistrationUserCreation().buildPage(context, hiddenForm);
    verify(hiddenForm).setAttribute("lookupOnlyNameFields", List.of("firstName"));
  }

  private static Map<String, Object> attr(String name, boolean protectedName) {
    return Map.of(
        "name",
        name,
        "displayName",
        name,
        "value",
        protectedName ? "stored-roster-name" : "",
        "annotations",
        Map.of(),
        "html5DataAnnotations",
        Map.of(),
        "readOnly",
        protectedName,
        "multivalued",
        false,
        "required",
        true);
  }
}
