<#--
 SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

<#-- Override of the OID4VP extension's global login-oid4vp-idp.ftl.
     Uses ${msg("digitalCertificateButton")} for the digital-certificates IDP,
     matching the uppercase style used in login.ftl. -->
<#import "oid4vp-template.ftl" as layout>
<@layout.registrationLayout displayInfo=false; section>
    <#if section = "header">
        ${msg("oid4vpLoginTitle")}
    <#elseif section = "form">
      <div id="oid4vp-login">

        <#-- Same-device redirect button -->
        <#if (sameDeviceEnabled!false) && (sameDeviceWalletUrl!'')?has_content>
            <div class="${properties.kcFormGroupClass!}">
                <a id="oid4vp-open-wallet"
                   href="${sameDeviceWalletUrl!''}"
                   class="${properties.kcButtonClass!} ${properties.kcButtonPrimaryClass!} ${properties.kcButtonBlockClass!} ${properties.kcButtonLargeClass!}"
                   style="display: block; text-align: center; text-decoration: none;">
                    ${msg("oid4vpOpenWalletApp")}
                </a>
            </div>
        </#if>

        <#-- Cross-device QR code -->
        <#if (crossDeviceEnabled!false) && (qrCodeBase64!'')?has_content>
            <div class="${properties.kcFormGroupClass!}" style="text-align: center; margin-top: 20px;">
                <#if (sameDeviceEnabled!false)>
                    <p style="margin-bottom: 10px;">${msg("oid4vpScanWithPhone")}</p>
                <#else>
                    <p style="margin-bottom: 10px;">${msg("oid4vpScanWithWalletApp")}</p>
                </#if>
                <img id="oid4vp-qr-code"
                     src="data:image/png;base64,${qrCodeBase64!''}"
                     alt="${msg("oid4vpQrCodeAlt")}"
                     data-wallet-url="${crossDeviceWalletUrl!''}"
                     style="max-width: 250px; border: 1px solid #ddd; padding: 10px; background: white;"/>
            </div>
        </#if>

        <#-- Time left before the link and the QR code stop working -->
        <#if (sameDeviceWalletUrl!'')?has_content || (crossDeviceWalletUrl!'')?has_content>
            <#assign expiresIn = requestUriExpiresInSeconds!0>
            <p id="oid4vp-request-uri-countdown"
               class="${properties.kcFormGroupClass!}"
               role="timer"
               data-expires-in-seconds="${expiresIn?c}"
               data-expired-url="${requestUriExpiredUrl!''}">
                ${msg("oid4vpLinkExpiresIn")}
                <span id="oid4vp-request-uri-remaining">${(expiresIn / 60)?floor?c}:${(expiresIn % 60)?string("00")}</span>
            </p>
            <script nonce="${cspNonce!}" src="${url.resourcesPath}/js/oid4vp-request-uri-countdown.js"></script>
        </#if>

        <#if (crossDeviceStatusUrl!'')?has_content && (crossDeviceEnabled!false)>
            <div id="oid4vp-cross-device-sse-config"
                 data-status-url="${crossDeviceStatusUrl!''}"
                 hidden></div>
            <script nonce="${cspNonce!}" src="${url.resourcesPath}/js/oid4vp-cross-device-sse.js"></script>
        </#if>
      </div>
    </#if>
</@layout.registrationLayout>
