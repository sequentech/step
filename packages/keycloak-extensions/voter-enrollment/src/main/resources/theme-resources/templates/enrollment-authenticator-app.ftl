<#--
    SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
    SPDX-License-Identifier: AGPL-3.0-only
    -->
<#import "template.ftl" as layout>
<@layout.registrationLayout displayMessage=!messagesPerField.existsError('totp'); section>
    <#if section = "header">
        ${msg("enrollmentAuthenticatorAppTitle")}
    <#elseif section = "form">
        <#assign app = enrollmentAuthenticatorApp>
        <ol id="kc-totp-settings">
            <li>
                <p>${msg("loginTotpStep1")}</p>
                <ul id="kc-totp-supported-apps">
                    <#list app.applications as application>
                        <li>${msg(application)}</li>
                    </#list>
                </ul>
            </li>
            <li>
                <p>${msg("loginTotpStep2")}</p>
                <img id="authenticator-app-qr" src="data:image/png;base64, ${app.qrCode}" alt="${msg("loginTotpScanBarcode")}">
                <p>${msg("loginTotpManualStep2")}</p>
                <p><span id="authenticator-app-key">${app.secret}</span></p>
                <ul>
                    <li>${msg("loginTotpType")}: ${msg("loginTotp.totp")}</li>
                    <li>${msg("loginTotpAlgorithm")}: ${app.algorithm}</li>
                    <li>${msg("loginTotpDigits")}: ${app.digits}</li>
                    <li>${msg("loginTotpInterval")}: ${app.period}</li>
                </ul>
            </li>
            <li>
                <p>${msg("loginTotpStep3")}</p>
            </li>
        </ol>
        <form id="kc-totp-settings-form" class="${properties.kcFormClass!}" action="${url.loginAction}" method="post">
            <div class="${properties.kcFormGroupClass!}">
                <label for="totp" class="${properties.kcLabelClass!}">${msg("authenticatorCode")}</label>
                <input type="text" id="totp" name="totp" autocomplete="one-time-code" inputmode="numeric"
                       class="${properties.kcInputClass!}" autofocus
                       aria-invalid="<#if messagesPerField.existsError('totp')>true</#if>"/>
                <#if messagesPerField.existsError('totp')>
                    <span id="input-error-otp-code" class="${properties.kcInputErrorMessageClass!}" aria-live="polite">
                        ${kcSanitize(messagesPerField.get('totp'))?no_esc}
                    </span>
                </#if>
            </div>
            <input type="submit" id="authenticator-app-submit"
                   class="${properties.kcButtonClass!} ${properties.kcButtonPrimaryClass!} ${properties.kcButtonBlockClass!} ${properties.kcButtonLargeClass!}"
                   value="${msg("doSubmit")}"/>
        </form>
        <script>
            // One code, one post; re-enabled if the post never navigates away.
            (function () {
                var form = document.getElementById("kc-totp-settings-form");
                var button = document.getElementById("authenticator-app-submit");
                form.addEventListener("submit", function (event) {
                    if (button.disabled) { event.preventDefault(); return; }
                    setTimeout(function () { button.disabled = true; }, 0);
                    setTimeout(function () { button.disabled = false; }, 12000);
                });
            })();
        </script>
    </#if>
</@layout.registrationLayout>
