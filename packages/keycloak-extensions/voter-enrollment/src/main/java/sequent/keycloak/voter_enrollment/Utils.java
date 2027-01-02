// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
// SPDX-FileCopyrightText: 2021,2022 Inventage AG
//
// SPDX-License-Identifier: AGPL-3.0-only

// Partially based in:
// https://github.dev/inventage/keycloak-custom/tree/tutorial-passkey/extensions/extension-passkey/src/main/java/com/inventage/keycloak/registration/Utils.java

package sequent.keycloak.voter_enrollment;

import com.fasterxml.jackson.core.JsonProcessingException;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.fasterxml.jackson.databind.node.ObjectNode;
import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.stream.Collectors;
import lombok.experimental.UtilityClass;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.FormContext;
import org.keycloak.credential.hash.PasswordHashProvider;
import org.keycloak.credential.hash.Pbkdf2PasswordHashProvider;
import org.keycloak.events.Details;
import org.keycloak.events.EventBuilder;
import org.keycloak.events.EventType;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.credential.PasswordCredentialModel;
import org.keycloak.protocol.oidc.OIDCLoginProtocol;
import org.keycloak.representations.userprofile.config.UPAttribute;
import org.keycloak.representations.userprofile.config.UPConfig;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.keycloak.userprofile.UserProfile;
import org.keycloak.userprofile.UserProfileContext;
import org.keycloak.userprofile.UserProfileProvider;

@UtilityClass
@JBossLog
public class Utils {
  public final String USER_STATUS_ATTRIBUTE = "user-status";
  public final String MULTIVALUE_SEPARATOR = "##";
  public static final String ERROR_MESSAGE_NOT_SENT = "messageNotSent";
  public static final String ERROR_USER_NOT_FOUND = "userNotFound";
  public static final String ERROR_MESSAGE_USER_NOT_FOUND = "User not found";
  public static final String ERROR_USER_ATTRIBUTES_NOT_UNSET = "User Attributes Not Unset";
  public static final String ERROR_USER_ATTRIBUTES_NOT_UNSET_ERROR =
      "userShouldHaveUnsetAttributes";
  public static final String ERROR_USER_ATTRIBUTES_NOT_UNIQUE = "User Attributes Not Unique";
  public static final String PHONE_NUMBER_ATTRIBUTE = "sequent.read-only.mobile-number";
  public static final String USER_PROFILE_ATTRIBUTES = "user_profile_attributes";
  public static final String AUTHENTICATOR_CLASS_NAME = "authenticator_class_name";
  public static final String SESSION_ID = "session_id";
  public static final String ERROR_GENERATING_APPROVAL = "approvalGenerationError";

  private static final String KEYS_USERDATA = "keyUserdata";
  private static final String KEYS_USERDATA_SEPARATOR = ";";
  private static final List<String> DEFAULT_KEYS_USERDATA =
      List.of(UserModel.FIRST_NAME, UserModel.LAST_NAME, UserModel.EMAIL, UserModel.USERNAME);
  private static final String USER_ID = "userId";

  /**
   * Notes that only authenticators set: the one-time code and link state, the verified email flag,
   * the verification outcome, the stored field list and the matched user. A form field with one of
   * these names is not stored as a note.
   */
  private static final Set<String> RESERVED_NOTES =
      Set.of(
          sequent.keycloak.authenticator.Utils.CODE,
          sequent.keycloak.authenticator.Utils.CODE_TTL,
          sequent.keycloak.authenticator.Utils.OTL_VISITED,
          sequent.keycloak.authenticator.Utils.EMAIL_VERIFIED,
          LookupAndUpdateUser.VERIFICATION_COMPLETED,
          LookupAndUpdateUser.VERIFICATION_STATUS,
          LookupAndUpdateUser.VERIFICATION_REJECTION_REASON,
          LookupAndUpdateUser.VERIFICATION_MISMATCHED_FIELDS,
          LookupAndUpdateUser.FIELDS_MATCH,
          KEYS_USERDATA,
          USER_ID);

  /**
   * Whether a submitted form field is stored as a note and listed in {@link #KEYS_USERDATA}: its
   * name is not reserved and does not contain the list separator.
   */
  private static boolean isStoredFormField(String key) {
    return !RESERVED_NOTES.contains(key) && !key.contains(KEYS_USERDATA_SEPARATOR);
  }

  String escapeJson(String value) {
    return value != null
        ? value.replace("\"", "\\\"").replace("\n", "\\n").replace("\r", "\\r")
        : null;
  }

  public static Locale getLocale(AuthenticationFlowContext context) {
    RealmModel realm = context.getRealm();
    KeycloakSession session = context.getSession();
    UserModel user = context.getUser();

    Locale locale;
    if (user != null) {
      locale = session.getContext().resolveLocale(user);
    } else {
      locale = session.getContext().resolveLocale(null);
      if (locale == null) {
        String defaultLocale = realm.getDefaultLocale();
        if (defaultLocale != null) {
          locale = Locale.forLanguageTag(defaultLocale);
        } else {
          locale = Locale.getDefault();
        }
      }
    }
    return locale;
  }

  /**
   * We store the user data entered in the registration form in the session notes. This information
   * will later be retrieved to create a user account.
   */
  static void storeUserDataInAuthSessionNotes(
      FormContext context, List<String> searchAttributesList) {
    storeUserDataInAuthSessionNotes(context, searchAttributesList, false, Set.of());
  }

  static void storeUserDataInAuthSessionNotes(
      FormContext context,
      List<String> searchAttributesList,
      boolean useMatchedEmail,
      Set<String> lookupOnlyFields) {
    log.info("storeUserDataInAuthSessionNotes: start");
    MultivaluedMap<String, String> formData = context.getHttpRequest().getDecodedFormParameters();
    AuthenticationSessionModel sessionModel = context.getAuthenticationSession();

    // Lookup user by attributes using form data
    UserModel user = Utils.lookupUserByFormData(context, searchAttributesList, formData);

    // Lookup uses the original form above. Do not carry lookup-only names into a later
    // profile-update action, including values left by an earlier step of this session.
    lookupOnlyFields.forEach(sessionModel::removeAuthNote);
    Map<Boolean, List<String>> fieldsByStored =
        formData.keySet().stream()
            .collect(
                Collectors.partitioningBy(
                    key ->
                        isStoredFormField(key)
                            && !lookupOnlyFields.contains(key)
                            && !(useMatchedEmail && UserModel.EMAIL.equals(key))));
    List<String> storedFields = fieldsByStored.get(true);
    List<String> ignoredFields = fieldsByStored.get(false);

    // We store each key
    String keys = Utils.serializeUserdataKeys(storedFields);

    log.debug(
        "storeUserDataInAuthSessionNotes: setAuthNote(" + Utils.KEYS_USERDATA + ", " + keys + ")");
    sessionModel.setAuthNote(Utils.KEYS_USERDATA, keys);

    storedFields.forEach(
        key -> {
          String values = Utils.serializeUserdataKeys(formData.get(key));
          log.debug("storeUserDataInAuthSessionNotes: setAuthNote(" + key + ", " + values + ")");
          sessionModel.setAuthNote(key, values);
        });
    if (!ignoredFields.isEmpty()) {
      log.warnv("storeUserDataInAuthSessionNotes: ignoring fields {0}", ignoredFields);
    }

    if (useMatchedEmail) {
      // Deferred OTP reads this note. Only the same roster match that supplies USER_ID can set it.
      String email = user == null ? null : user.getEmail();
      if (email == null || email.isBlank()) {
        sessionModel.removeAuthNote(UserModel.EMAIL);
      } else {
        sessionModel.setAuthNote(UserModel.EMAIL, email);
      }
    }
    if (user != null) {
      sessionModel.setAuthNote(USER_ID, user.getId());
    } else {
      sessionModel.removeAuthNote(USER_ID);
    }
  }

  /** We retrieve the user data stored in the session notes and create a new user in this realm. */
  static void createUserFromAuthSessionNotes(AuthenticationFlowContext context) {
    MultivaluedMap<String, String> formData = context.getHttpRequest().getDecodedFormParameters();
    MultivaluedMap<String, String> userAttributes = new MultivaluedHashMap<>();

    AuthenticationSessionModel authenticationSession = context.getAuthenticationSession();
    List<String> keysUserdata =
        Utils.deserializeUserdataKeys(authenticationSession.getAuthNote(Utils.KEYS_USERDATA));

    // keys userdata is transmitted from the UserCreationPasskeyAction class.
    if (keysUserdata != null) {
      for (String key : keysUserdata) {
        String value = authenticationSession.getAuthNote(key);
        if (value != null) {
          userAttributes.add(key, value);
        }
      }
    } // In case that another custom FormAction than UserCreationPasskey is used.
    else {
      for (String key : DEFAULT_KEYS_USERDATA) {
        String value = authenticationSession.getAuthNote(key);
        if (value != null) {
          userAttributes.add(key, value);
        }
      }
    }

    String email = formData.getFirst(UserModel.EMAIL);
    String username = formData.getFirst(UserModel.USERNAME);

    if (context.getRealm().isRegistrationEmailAsUsername()) {
      username = email;
    }

    context
        .getEvent()
        .detail(Details.USERNAME, username)
        .detail(Details.REGISTER_METHOD, "form")
        .detail(Details.EMAIL, email);

    KeycloakSession session = context.getSession();

    UserProfileProvider profileProvider = session.getProvider(UserProfileProvider.class);
    UserProfile profile = profileProvider.create(UserProfileContext.REGISTRATION, userAttributes);
    UserModel user = profile.create();

    user.setEnabled(true);
    context.setUser(user);

    context.getAuthenticationSession().setClientNote(OIDCLoginProtocol.LOGIN_HINT_PARAM, username);

    context.getEvent().user(user);
    context.getEvent().success();
    context.newEvent().event(EventType.LOGIN);
    context
        .getEvent()
        .client(context.getAuthenticationSession().getClient().getClientId())
        .detail(Details.REDIRECT_URI, context.getAuthenticationSession().getRedirectUri())
        .detail(Details.AUTH_METHOD, context.getAuthenticationSession().getProtocol());
    String authType = context.getAuthenticationSession().getAuthNote(Details.AUTH_TYPE);
    if (authType != null) {
      context.getEvent().detail(Details.AUTH_TYPE, authType);
    }
  }

  static UserModel lookupUserByFormData(
      FormContext context, List<String> attributes, MultivaluedMap<String, String> formData) {
    log.info("lookupUserByFormData(): start");
    KeycloakSession session = context.getSession();
    RealmModel realm = context.getRealm();

    if (attributes.isEmpty()) {
      return null;
    }

    Map<String, String> searchValues = new HashMap<>();
    for (String attribute : attributes) {
      String value = formData.getFirst(attribute);
      if (value == null || value.isBlank()) {
        log.infov("lookupUserByFormData(): search attribute {0} was not provided", attribute);
        return null;
      }
      searchValues.put(attribute, value.trim());
    }
    searchValues.put(UserModel.EXACT, Boolean.TRUE.toString());

    List<UserModel> users =
        session
            .users()
            .searchForUserStream(realm, searchValues)
            .limit(2)
            .collect(Collectors.toList());

    if (users.size() != 1) {
      log.infov("lookupUserByFormData(): {0} users matched the search attributes", users.size());
      return null;
    }
    return users.get(0);
  }

  private static String serializeUserdataKeys(Collection<String> keys, String separator) {
    return String.join(separator, keys);
  }

  private static String serializeUserdataKeys(Collection<String> keys) {
    return serializeUserdataKeys(keys, KEYS_USERDATA_SEPARATOR);
  }

  private static List<String> deserializeUserdataKeys(String key, String separator) {
    if (key == null || key.isEmpty()) {
      return Collections.emptyList();
    }
    return List.of(key.split(separator));
  }

  private static List<String> deserializeUserdataKeys(String key) {
    return deserializeUserdataKeys(key, KEYS_USERDATA_SEPARATOR);
  }

  /**
   * Recovers the values of an attribute stored in the auth notes.
   *
   * @param context
   * @param attribute attribute to recover the values from
   * @return a collection of values in string format
   */
  public static List<String> getAttributeValuesFromAuthNote(
      AuthenticationFlowContext context, String attribute) {
    return Utils.deserializeUserdataKeys(context.getAuthenticationSession().getAuthNote(attribute));
  }

  /** Recovers the user stored in the auth notes. */
  public static UserModel lookupUserByAuthNotes(AuthenticationFlowContext context) {
    String userId = context.getAuthenticationSession().getAuthNote(USER_ID);

    return context.getSession().users().getUserById(context.getRealm(), userId);
  }

  public String getUserAttributesString(UserModel user) {
    if (user != null) {
      Map<String, List<String>> attributes = user.getAttributes();
      ObjectMapper mapper = new ObjectMapper();
      ObjectNode attributesJson = mapper.createObjectNode();

      for (String attributeName : attributes.keySet()) {
        String value = attributes.get(attributeName).get(0);
        if (value != null) {
          attributesJson.put(attributeName, value);
        }
      }

      return attributesJson.toString();
    }
    return null;
  }

  public Map<String, String> buildApplicantData(
      KeycloakSession session, AuthenticationSessionModel authSession)
      throws JsonProcessingException {
    List<UPAttribute> realmsAttributes = getRealmUserProfileAttributes(session);
    Map<String, String> applicantData = new HashMap<>();

    for (UPAttribute attribute : realmsAttributes) {
      String authNoteValue = authSession.getAuthNote(attribute.getName());

      if (authNoteValue != null && !authNoteValue.isBlank())
        applicantData.put(attribute.getName(), authNoteValue);
    }

    return applicantData;
  }

  public PasswordCredentialModel buildPassword(KeycloakSession session, String rawPassword) {
    RealmModel realm = session.getContext().getRealm();

    // Use the Pbkdf2PasswordHashProvider
    Pbkdf2PasswordHashProvider hashProvider =
        (Pbkdf2PasswordHashProvider)
            session.getProvider(PasswordHashProvider.class, "pbkdf2-sha256");

    int hashIterations = realm.getPasswordPolicy().getHashIterations();

    // Create a PasswordCredentialModel
    return hashProvider.encodedCredential(rawPassword, hashIterations);
  }

  public void buildEventDetails(
      EventBuilder builder,
      AuthenticationSessionModel authSession,
      UserModel user,
      KeycloakSession session,
      String className) {
    List<UPAttribute> realmsAttributes = getRealmUserProfileAttributes(session);
    for (UPAttribute attribute : realmsAttributes) {
      String authNoteValue = authSession.getAuthNote(attribute.getName());
      builder.detail(attribute.getName(), authNoteValue);
    }
    if (user != null) {
      builder.user(user.getId());
      builder.detail(USER_PROFILE_ATTRIBUTES, getUserAttributesString(user));
    } else {
      String userId = authSession.getAuthNote(USER_ID);
      builder.user(userId);
    }
    builder.detail(AUTHENTICATOR_CLASS_NAME, className);
    builder.detail(SESSION_ID, authSession.getParentSession().getId());
  }

  public List<UPAttribute> getRealmUserProfileAttributes(KeycloakSession session) {
    UserProfileProvider userProfileProvider = session.getProvider(UserProfileProvider.class);
    UPConfig userProfileMetadata = userProfileProvider.getConfiguration();
    return userProfileMetadata.getAttributes();
  }

  public static int parseInt(String s, int defaultValue) {
    if (s == null) return defaultValue;
    try {
      return Integer.parseInt(s);
    } catch (NumberFormatException x) {
      return defaultValue;
    }
  }
}
