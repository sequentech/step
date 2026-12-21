// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The authenticator app's words: the enrollment option, the set-up page and the code page.
// Keycloak's labels for the key's settings and the apps' names come from the server's bundles.
export type AuthenticatorAppCopy = {
    option: string
    optionHelp: string
    setupTitle: string
    setupLead: string
    installStep: string
    scanStep: string
    manualIntro: string
    accountLabel: string
    keyLabel: string
    seconds: (count: number) => string
    copyKey: string
    keyCopied: string
    copyFailed: string
    codeStep: (digits: number) => string
    codeLabel: string
    qrAlt: string
    signInTitle: string
    signInInstruction: string
    credentialChoice: string
    tryAnotherWay: string
}

const translations: Record<string, AuthenticatorAppCopy> = {
    en: {
        option: "Authenticator app",
        optionHelp:
            "We will email you a code to confirm your address. Then you will set up Google Authenticator or Microsoft Authenticator, which gives you a code each time you sign in.",
        setupTitle: "Set up your authenticator app",
        setupLead: "Each time you sign in, you will enter a code from this app.",
        installStep: "Install one of these apps on your phone:",
        scanStep: "In the app, add an account and scan this QR code.",
        manualIntro: "If you can’t scan the code, enter these details in the app:",
        accountLabel: "Account name",
        keyLabel: "Key",
        seconds: (count) => `${count} seconds`,
        copyKey: "Copy key",
        keyCopied: "Key copied",
        copyFailed: "Couldn’t copy. Select the key and copy it instead.",
        codeStep: (digits) => `Enter the ${digits}-digit code the app shows.`,
        codeLabel: "Code from the app",
        qrAlt: "QR code for the authenticator app",
        signInTitle: "Enter the code from your authenticator app",
        signInInstruction: "Open the authenticator app on your phone and enter the code it shows.",
        credentialChoice: "Choose the app to use",
        tryAnotherWay: "Try another way",
    },
    es: {
        option: "App de autenticación",
        optionHelp:
            "Le enviaremos un código por email para confirmar su dirección. Después configurará Google Authenticator o Microsoft Authenticator, que le dará un código cada vez que inicie sesión.",
        setupTitle: "Configure su app de autenticación",
        setupLead: "Cada vez que inicie sesión, introducirá un código de esta app.",
        installStep: "Instale una de estas apps en su teléfono:",
        scanStep: "En la app, añada una cuenta y escanee este código QR.",
        manualIntro: "Si no puede escanear el código, introduzca estos datos en la app:",
        accountLabel: "Nombre de la cuenta",
        keyLabel: "Clave",
        seconds: (count) => `${count} segundos`,
        copyKey: "Copiar la clave",
        keyCopied: "Clave copiada",
        copyFailed: "No se pudo copiar. Seleccione la clave y cópiela.",
        codeStep: (digits) => `Introduzca el código de ${digits} dígitos que muestra la app.`,
        codeLabel: "Código de la app",
        qrAlt: "Código QR para la app de autenticación",
        signInTitle: "Introduzca el código de su app de autenticación",
        signInInstruction:
            "Abra la app de autenticación en su teléfono e introduzca el código que muestra.",
        credentialChoice: "Elija la app que va a usar",
        tryAnotherWay: "Probar de otra manera",
    },
    tl: {
        option: "App na authenticator",
        optionHelp:
            "Padadalhan ka namin ng code sa email para kumpirmahin ang iyong address. Pagkatapos, ise-set up mo ang Google Authenticator o Microsoft Authenticator, na magbibigay sa iyo ng code tuwing magsa-sign in ka.",
        setupTitle: "I-set up ang iyong app na authenticator",
        setupLead: "Tuwing magsa-sign in ka, maglalagay ka ng code mula sa app na ito.",
        installStep: "Mag-install ng isa sa mga app na ito sa iyong telepono:",
        scanStep: "Sa app, magdagdag ng account at i-scan ang QR code na ito.",
        manualIntro: "Kung hindi mo ma-scan ang code, ilagay na lang ang mga detalyeng ito sa app:",
        accountLabel: "Pangalan ng account",
        keyLabel: "Key",
        seconds: (count) => `${count} segundo`,
        copyKey: "Kopyahin ang key",
        keyCopied: "Nakopya na ang key",
        copyFailed: "Hindi makopya. Piliin ang key at kopyahin ito.",
        codeStep: (digits) => `Ilagay ang ${digits}-digit na code na ipinapakita ng app.`,
        codeLabel: "Code mula sa app",
        qrAlt: "QR code para sa app na authenticator",
        signInTitle: "Ilagay ang code mula sa iyong app na authenticator",
        signInInstruction:
            "Buksan ang app na authenticator sa iyong telepono at ilagay ang code na ipinapakita nito.",
        credentialChoice: "Piliin ang app na gagamitin",
        tryAnotherWay: "Sumubok ng ibang paraan",
    },
    ca: {
        option: "Aplicació d'autenticació",
        optionHelp:
            "Us enviarem un codi per correu electrònic per confirmar la vostra adreça. Després configurareu Google Authenticator o Microsoft Authenticator, que us donarà un codi cada vegada que inicieu la sessió.",
        setupTitle: "Configureu la vostra aplicació d'autenticació",
        setupLead: "Cada vegada que inicieu la sessió, introduireu un codi d'aquesta aplicació.",
        installStep: "Instal·leu una d'aquestes aplicacions al telèfon:",
        scanStep: "A l'aplicació, afegiu un compte i escanegeu aquest codi QR.",
        manualIntro: "Si no podeu escanejar el codi, introduïu aquestes dades a l'aplicació:",
        accountLabel: "Nom del compte",
        keyLabel: "Clau",
        seconds: (count) => `${count} segons`,
        copyKey: "Copia la clau",
        keyCopied: "S'ha copiat la clau",
        copyFailed: "No s'ha pogut copiar. Seleccioneu la clau i copieu-la.",
        codeStep: (digits) => `Introduïu el codi de ${digits} xifres que mostra l'aplicació.`,
        codeLabel: "Codi de l'aplicació",
        qrAlt: "Codi QR per a l'aplicació d'autenticació",
        signInTitle: "Introduïu el codi de la vostra aplicació d'autenticació",
        signInInstruction:
            "Obriu l'aplicació d'autenticació al telèfon i introduïu el codi que mostra.",
        credentialChoice: "Trieu l'aplicació que fareu servir",
        tryAnotherWay: "Prova d'una altra manera",
    },
    eu: {
        option: "Autentifikazio-aplikazioa",
        optionHelp:
            "Kode bat bidaliko dizugu posta elektronikoz zure helbidea berresteko. Ondoren, Google Authenticator edo Microsoft Authenticator konfiguratuko duzu, eta saioa hasten duzun bakoitzean kode bat emango dizu.",
        setupTitle: "Konfiguratu zure autentifikazio-aplikazioa",
        setupLead: "Saioa hasten duzun bakoitzean, aplikazio honetako kode bat idatziko duzu.",
        installStep: "Instalatu aplikazio hauetako bat zure telefonoan:",
        scanStep: "Aplikazioan, gehitu kontu bat eta eskaneatu QR kode hau.",
        manualIntro: "Kodea eskaneatu ezin baduzu, idatzi datu hauek aplikazioan:",
        accountLabel: "Kontuaren izena",
        keyLabel: "Gakoa",
        seconds: (count) => `${count} segundo`,
        copyKey: "Kopiatu gakoa",
        keyCopied: "Gakoa kopiatu da",
        copyFailed: "Ezin izan da kopiatu. Hautatu gakoa eta kopiatu.",
        codeStep: (digits) => `Idatzi aplikazioak erakusten duen ${digits} digituko kodea.`,
        codeLabel: "Aplikazioaren kodea",
        qrAlt: "Autentifikazio-aplikaziorako QR kodea",
        signInTitle: "Idatzi zure autentifikazio-aplikazioaren kodea",
        signInInstruction:
            "Ireki telefonoko autentifikazio-aplikazioa eta idatzi erakusten duen kodea.",
        credentialChoice: "Aukeratu erabiliko duzun aplikazioa",
        tryAnotherWay: "Saiatu beste modu batean",
    },
    gl: {
        option: "Aplicación de autenticación",
        optionHelp:
            "Enviarémoslle un código por correo electrónico para confirmar o seu enderezo. Despois configurará Google Authenticator ou Microsoft Authenticator, que lle dará un código cada vez que inicie sesión.",
        setupTitle: "Configure a súa aplicación de autenticación",
        setupLead: "Cada vez que inicie sesión, introducirá un código desta aplicación.",
        installStep: "Instale unha destas aplicacións no seu teléfono:",
        scanStep: "Na aplicación, engada unha conta e escanee este código QR.",
        manualIntro: "Se non pode escanear o código, introduza estes datos na aplicación:",
        accountLabel: "Nome da conta",
        keyLabel: "Clave",
        seconds: (count) => `${count} segundos`,
        copyKey: "Copiar a clave",
        keyCopied: "Clave copiada",
        copyFailed: "Non se puido copiar. Seleccione a clave e cópiea.",
        codeStep: (digits) => `Introduza o código de ${digits} díxitos que mostra a aplicación.`,
        codeLabel: "Código da aplicación",
        qrAlt: "Código QR para a aplicación de autenticación",
        signInTitle: "Introduza o código da súa aplicación de autenticación",
        signInInstruction:
            "Abra a aplicación de autenticación no seu teléfono e introduza o código que mostra.",
        credentialChoice: "Escolla a aplicación que vai usar",
        tryAnotherWay: "Probar doutro xeito",
    },
    fr: {
        option: "Application d’authentification",
        optionHelp:
            "Nous vous enverrons un code par e-mail pour confirmer votre adresse. Vous configurerez ensuite Google Authenticator ou Microsoft Authenticator, qui vous donnera un code à chaque connexion.",
        setupTitle: "Configurez votre application d’authentification",
        setupLead: "À chaque connexion, vous saisirez un code de cette application.",
        installStep: "Installez l’une de ces applications sur votre téléphone\u00a0:",
        scanStep: "Dans l’application, ajoutez un compte et scannez ce code QR.",
        manualIntro:
            "Si vous ne pouvez pas scanner le code, saisissez ces informations dans l’application\u00a0:",
        accountLabel: "Nom du compte",
        keyLabel: "Clé",
        seconds: (count) => `${count}\u00a0secondes`,
        copyKey: "Copier la clé",
        keyCopied: "Clé copiée",
        copyFailed: "Impossible de copier. Sélectionnez la clé et copiez-la.",
        codeStep: (digits) =>
            `Saisissez le code à ${digits}\u00a0chiffres affiché par l’application.`,
        codeLabel: "Code de l’application",
        qrAlt: "Code QR pour l’application d’authentification",
        signInTitle: "Saisissez le code de votre application d’authentification",
        signInInstruction:
            "Ouvrez l’application d’authentification sur votre téléphone et saisissez le code affiché.",
        credentialChoice: "Choisissez l’application à utiliser",
        tryAnotherWay: "Essayer une autre méthode",
    },
    nl: {
        option: "Authenticator-app",
        optionHelp:
            "We sturen u een code per e-mail om uw adres te bevestigen. Daarna stelt u Google Authenticator of Microsoft Authenticator in, die u elke keer dat u zich aanmeldt een code geeft.",
        setupTitle: "Stel uw authenticator-app in",
        setupLead: "Elke keer dat u zich aanmeldt, voert u een code uit deze app in.",
        installStep: "Installeer een van deze apps op uw telefoon:",
        scanStep: "Voeg in de app een account toe en scan deze QR-code.",
        manualIntro: "Kunt u de code niet scannen? Voer dan deze gegevens in de app in:",
        accountLabel: "Accountnaam",
        keyLabel: "Sleutel",
        seconds: (count) => `${count} seconden`,
        copyKey: "Sleutel kopiëren",
        keyCopied: "Sleutel gekopieerd",
        copyFailed: "Kopiëren is mislukt. Selecteer de sleutel en kopieer die.",
        codeStep: (digits) => `Voer de code van ${digits} cijfers in die de app toont.`,
        codeLabel: "Code uit de app",
        qrAlt: "QR-code voor de authenticator-app",
        signInTitle: "Voer de code uit uw authenticator-app in",
        signInInstruction:
            "Open de authenticator-app op uw telefoon en voer de code in die deze toont.",
        credentialChoice: "Kies de app die u gebruikt",
        tryAnotherWay: "Op een andere manier proberen",
    },
}

/** The words in the page's language, or in English for a language without them. */
export function getAuthenticatorAppCopy(
    languageTag: string
): AuthenticatorAppCopy & {languageTag: string} {
    const language = languageTag.split("-")[0].toLowerCase()
    const translated = Object.prototype.hasOwnProperty.call(translations, language)
    return {
        ...translations[translated ? language : "en"],
        languageTag: translated ? languageTag : "en",
    }
}
