<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

# Custom elements for the login pages of Ironkeep

What no form can do on the pages that our modules add: a code with a countdown, the camera, a phone number, settings for
people who see badly. Each element is one JavaScript file without dependencies, which a module embeds and names in its
page.

## How a page gets one

```rust
const EXTENSION: Extension = Extension {
    name: "otp",
    assets: &[Asset {
        path: "web/otp-input.js",
        kind: "text/javascript; charset=utf-8",
        content: include_bytes!("../../../web/dist/otp-input.js"),
    }],
    // ..
};

Page::new(..).widget("sequent-otp-input", "otp/web/otp-input.js", json!({"code": {"label": ".."}}))
```

- The page sets the property `data`. New data draws the element again. It is always an object, and its texts are already
  in the language of the page. Places for what only the browser knows stay as they are: `{0}`.
- The element sends a `CustomEvent` named `answer`, whose `detail` has names with their values. The page sends its form
  with them. They are strings, and the server has to check them like everything else that a browser sends.
- `covers` lists the names of the form's fields and buttons that the element has itself. The form has to have all of them,
  for people without scripts. A page that knows `covers` leaves them out as soon as the element is there. One that does not
  shows both.
- Elements draw into the page itself, without a shadow root, and take the look from its `--ik-*` variables. All their
  rules are in the layer `sequent`, so that the look of a realm wins.

They work with the policy of the pages: no markup from strings, no `style` attributes, no pictures from memory, nothing
from other servers. The tests apply the parts of that policy that the browser can be told in a page.

## The elements

The interfaces in the sources describe the data. This is what they are for.

| Element                    | File                  | Data                                           | Answers                                                                           |
| -------------------------- | --------------------- | ---------------------------------------------- | --------------------------------------------------------------------------------- |
| `sequent-otp-input`        | `otp-input.js`        | `OtpInputData` in `src/otp-input.ts`           | `code`, or `resend=true`, or the name and value of another button                 |
| `sequent-document-capture` | `document-capture.js` | `DocumentCaptureData` in `src/capture/data.ts` | `action=capture` when all is done, or `action=retry`; both with words for the log |
| `sequent-phone-input`      | `phone-input.js`      | `PhoneInputData` in `src/phone-input.ts`       | the number as `+34612345678` under its name, and `country_code=es`                |
| `sequent-accessibility`    | `accessibility.js`    | `AccessibilityData` in `src/accessibility.ts`  | nothing: it changes the page itself                                               |
| `sequent-language`         | `language.js`         | `LanguageData` in `src/language.ts`            | nothing: it remembers the language for the portals                                |
| `sequent-recaptcha`        | `recaptcha.js`        | `RecaptchaData` in `src/recaptcha.ts`          | nothing by itself: the page asks it for `g-recaptcha-response` before it sends    |

### `sequent-otp-input`

One field that looks like boxes, so that autofill, pasting and screen readers work. A complete code moves the focus to the
button and is not sent by itself. The countdown goes on where the server says it is (`resend.left`), and starts anew with
every request. Without `code` there are only the buttons, for a page whose form has the field.

### `sequent-document-capture`

The pages of the scanner service in a frame over the whole window, first for the document and then for the face. If the
server asks for it, a photo of the person with the document follows. The browser takes it by itself after some seconds
without movement, and people look at it before it is sent.

- The policy of the page has to allow the frames: `frame-src` needs the origin of the service unless it is ours.
- `TEXT_KEYS` in `src/capture/data.ts` lists the texts. A missing one shows its key.
- The choice between the cameras is there only if the service's pages come from our origin, because the browser lets
  nobody else into a frame.
- Without a camera there is an explanation. Only `holding.file` lets people choose a photo from their device: such a photo
  may be of any age, and the server has to want that.
- The server decides what a scan is worth. Nothing that the element answers says that somebody passed.

The rules for messages, cameras and stillness are those of `packages/keycloak-ui/src/login/scanovate`, imported from
there, so both login pages behave alike. Their tests are there too.

### `sequent-phone-input`

A list of countries and a number. It understands numbers as people write them: `+34 612..`, `0034612..`, or `0171..` inside
of the chosen country. The time zone decides which country comes first. With `submit` it has a button of its own and
answers. Without, two hidden inputs go out with the form that the element stands in, which has to be around it.

### `sequent-accessibility`

A button for a dialog with the size of the text, contrast, spacing and motion. The choices are in the cookie
`USER_ACCESSIBILITY` for all sites of the same owner, and in attributes of `<html>`, both as in the voting portal. Loading the
file is enough for what was chosen before to hold on a page. `texts` is the block `accessibility` of the portal's
translations (`packages/ui-core/src/translations`).

### `sequent-recaptcha`

reCAPTCHA v3 has no other way than a script of its own in the page. So the page names the folders of that server for its
policy (`Page::script`, `Page::connect` and `Page::frame` in Rust), and only that page does. The element has the method
`prepare`, which the page calls when somebody sends the form. Without an answer the form stays where it is, and people
read why. The next try loads the script again.

## Working on them

There are no packages of its own to install yet: the versions in `package.json` are those of `packages/keycloak-ui`.

```sh
yarn typecheck
yarn test    # in Chromium
yarn build   # writes dist/
node build.ts --check   # says whether dist/ is what the sources make
```

`dist/` is in the repository, because the Rust crates embed the files and are built without Node. Build again and commit
the result with every change of the sources, also of those in `scanovate`. Another version of Vite may write other files
from the same sources.
