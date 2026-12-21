// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.truststore;

import java.security.KeyStore;
import java.security.cert.X509Certificate;
import java.util.List;
import java.util.Map;
import java.util.function.Supplier;
import javax.net.ssl.SSLSocketFactory;
import javax.security.auth.x500.X500Principal;
import org.keycloak.common.enums.HostnameVerificationPolicy;
import org.keycloak.truststore.TruststoreProvider;

/**
 * Truststore of an election event realm: voter certificates are checked only against the event's
 * own CAs, and outgoing TLS only against the global truststore.
 *
 * <p>Keycloak builds its HTTP client once, from the {@link #getTruststore()} of the first session
 * that needs it, and then shares it between all realms. An event's CAs must therefore never be
 * returned there.
 */
class RealmTruststoreProvider implements TruststoreProvider {

  /** The event's own CAs, possibly none. */
  private final TruststoreProvider eventCas;

  /** Supplies the current global truststore, which a refresh can replace. */
  private final Supplier<? extends TruststoreProvider> global;

  /**
   * Creates the truststore of one event realm.
   *
   * @param eventCas the event's own CAs, possibly none
   * @param global supplies the current global truststore, which a refresh can replace
   */
  RealmTruststoreProvider(
      TruststoreProvider eventCas, Supplier<? extends TruststoreProvider> global) {
    this.eventCas = eventCas;
    this.global = global;
  }

  @Override
  public HostnameVerificationPolicy getPolicy() {
    return global.get().getPolicy();
  }

  @Override
  public SSLSocketFactory getSSLSocketFactory() {
    return global.get().getSSLSocketFactory();
  }

  @Override
  public KeyStore getTruststore() {
    return global.get().getTruststore();
  }

  /** Keycloak looks up here the issuer of a voter certificate when it checks its revocation. */
  @Override
  public Map<X500Principal, List<X509Certificate>> getRootCertificates() {
    return eventCas.getRootCertificates();
  }

  @Override
  public Map<X500Principal, List<X509Certificate>> getIntermediateCertificates() {
    return eventCas.getIntermediateCertificates();
  }

  @Override
  public KeyStore getHttpsTruststore() {
    return eventCas.getHttpsTruststore();
  }

  @Override
  public Map<X500Principal, List<X509Certificate>> getHttpsRootCertificates() {
    return eventCas.getHttpsRootCertificates();
  }

  @Override
  public Map<X500Principal, List<X509Certificate>> getHttpsIntermediateCertificates() {
    return eventCas.getHttpsIntermediateCertificates();
  }

  @Override
  public void close() {}
}
