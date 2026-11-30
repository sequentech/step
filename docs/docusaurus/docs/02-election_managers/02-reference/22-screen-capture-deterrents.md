---
id: screen_capture_deterrents
title: Screen-Capture Deterrents
sidebar_position: 22
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

The ballot screen and the review screen of the Voting Portal show how the voter is voting. A
screenshot, a screen recording or a printout of them can be shown to someone else as proof of
a vote, which is what vote buying and coercion rely on. At `warn`, the screen-capture
deterrents tell the voter the ballot is secret and mark the ballot screens with that rule. At
`warn-and-mask` they also cover the ballot while the window is not in use and keep it off
paper.

A web page cannot prevent every capture. This page describes what each control does, what it
cannot do and the risks that remain, so that an election authority can decide what else it
needs outside the Voting Portal.

---

## Summary

| Control                                                                 | Policy                  | What it does                                                                                                | What it cannot do                                                                             |
| ----------------------------------------------------------------------- | ----------------------- | ----------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| [Display-capture permission policy](#display-capture-permission-policy) | Always on               | The portal's pages, and frames inside them, cannot start a screen capture through the browser.              | Stop captures made by the operating system, other applications, other websites or extensions. |
| [Notice](#notice)                                                       | `warn`, `warn-and-mask` | Tells the voter, on the start screen before the ballot, that the ballot is secret and must not be captured. | Stop a voter who decides to capture it.                                                       |
| [Reminders](#reminders)                                                 | `warn`, `warn-and-mask` | Reminds the voter after a PrintScreen key press and on returning to the page.                               | Detect screenshot shortcuts that the operating system handles itself.                         |
| [Watermark](#watermark)                                                 | `warn`, `warn-and-mask` | Writes the rule over the ballot and review screens, so that it is part of any capture of them.              | Survive cropping or editing, or tell who took a capture: by design, it identifies no one.     |
| [Cover](#cover-while-the-page-is-hidden-or-unfocused)                   | `warn-and-mask`         | Hides the ballot while the page is hidden or the window does not have the focus.                            | Hide the ballot from a capture taken while the page still has the focus.                      |
| [Print block](#print-block)                                             | `warn-and-mask`         | The ballot and review screens print only a line saying that printing the ballot is not allowed.             | Stop a screenshot or photo from being printed later.                                          |
| [Clipboard overwrite](#clipboard-overwrite-after-printscreen)           | `warn-and-mask`         | Empties the clipboard after a PrintScreen key press, removing the screenshot the key can put there.         | Remove a screenshot saved as a file, or one taken afterwards.                                 |

---

## Setting the policy

The deterrents are configured per election event, in **Election Event → Data → Ballot
Design**, with the **Screen-capture deterrents** select:

| Choice                                                                                                      | Wire value      | Behavior                                                                                      |
| ----------------------------------------------------------------------------------------------------------- | --------------- | --------------------------------------------------------------------------------------------- |
| **None**                                                                                                    | `disabled`      | None of the controls below, except the display-capture permission policy, which is always on. |
| **Notice, reminders and watermark**                                                                         | `warn`          | The notice, the reminders and the watermark.                                                  |
| **Notice, reminders and watermark; the ballot is covered when the window is not in use and does not print** | `warn-and-mask` | Everything in `warn`, plus the cover, the print block and the clipboard overwrite.            |

The value is stored in the event's presentation as `screen_capture_policy`. The valid values
are `disabled`, `warn` and `warn-and-mask`. An event without the field behaves as `disabled`.

The default depends on how the event was made:

- Older events, and events created in any way other than Election Architect, stay `disabled`.
  In the Admin Portal, the event's data tab saves `disabled` the first time the event is saved
  without a value.
- A new configuration built in Election Architect starts with `warn-and-mask`, unless its
  workbook names a value.
- An existing event reopened in Election Architect keeps its value. One with no value comes
  back as an explicit `disabled`, which means the same.

A workbook names a value in either of these places. To turn the deterrents off, the value is
`disabled`:

- on the `ElectionEvent` sheet, in a `presentation.screen_capture_policy` column;
- on the `Parameters` sheet, in a row with the key
  `election_event.presentation.screen_capture_policy`. This row is applied after the
  `ElectionEvent` row, so it wins over it.

Election Architect refuses any other value, such as `mask` or `WARN`.

The change reaches voters with the next publication of the event.

---

## The controls

### Display-capture permission policy

Whatever the policy, the Voting Portal's pages are served with this HTTP response header:

```
Permissions-Policy: display-capture=()
```

Browsers that enforce the header do not let the portal's pages, or any frame embedded in them,
use the Screen Capture API (`getDisplayMedia()`), which is how a web page asks to record the
screen, a window or a tab. A script injected into the portal, or a page framed by it, cannot
start a recording of the ballot from inside the portal. The portal never captures the display
itself, so none of its features are affected. The header does not restrict the camera or the
microphone.

The portal's container image sends the header, and a reverse proxy in front of the portal can
send it as well. A proxy that replaces the `Permissions-Policy` header, or adds one of its own,
must keep `display-capture=()` in it. The identity provider's voter enrollment pages send the
same directive, and their identity checks still use the camera. To check what a deployment
sends:

```sh
curl -sI https://voting.example.com/ | grep -i permissions-policy
```

What it cannot do:

- It only governs what the portal's own pages ask the browser for. Another website, in another
  tab or window, can still capture the screen, the portal's tab included, if the voter accepts
  the browser's sharing prompt.
- Screenshots and recordings made by the operating system, by the browser's own tools, by
  extensions or by other applications do not go through this API, and the header does not
  affect them.
- Browsers that do not implement Permissions Policy, or its `display-capture` feature, ignore
  the header.

### Notice

With `warn` or `warn-and-mask`, a notice headed **Your ballot is secret** asks the voter not to
take screenshots, screen recordings, photos or prints of the ballot, and not to show it to
anyone. It is part of the start screen, above the button that starts the vote. The ballot and
review screens don't repeat it.

What it cannot do: it informs; it does not stop a voter who decides to capture the ballot.

### Reminders

With `warn` or `warn-and-mask`, a reminder appears at the top of the ballot and review screens:

- after a PrintScreen key press, where the browser passes that key to the page;
- when the voter comes back to the page after it was hidden, for example after switching to
  another application or tab. With `warn-and-mask`, also when the browser window gets the
  focus back;
- with `warn-and-mask`, after Ctrl+P (Cmd+P on macOS), which then does not open the print
  dialog (see the [print block](#print-block)).

The reminder on coming back to the page closes by itself after two seconds, and it doesn't
replace a reminder that is still open. The reminders after PrintScreen and after Ctrl+P
(Cmd+P) stay until the voter closes them.

What they cannot do: a reminder comes after the event and does not undo it. Screenshot
shortcuts that the operating system handles itself, such as the macOS shortcuts or the button
combinations of phones and tablets, never reach the page and bring no reminder.

### Watermark

With `warn` or `warn-and-mask`, a watermark over the ballot and review screens says that this
is a secret ballot that must not be captured. It is a faint diagonal line of text, repeated
across the whole window, over the ballot and the page header and under dialogs and reminders.
It is part of any screenshot or recording of those screens, so a capture shown to someone else
carries the rule with it.

The watermark is the same for every voter. It never shows the voter's name or identifiers, the
Ballot ID, the time or anything else that could tie a capture to a voter or to a ballot. See
[why the watermark does not identify the voter](#why-the-watermark-does-not-identify-the-voter).

The watermark does not take clicks, taps or the keyboard focus, and it is hidden from assistive
technology.

What it cannot do: it does not prevent a capture, and it can be cropped or edited out of an
image.

### Cover while the page is hidden or unfocused

With `warn-and-mask`, the ballot and review screens are covered while the page is hidden
(another tab or application is in front, the browser is minimized or the screen is locked) or
while the browser window does not have the focus. The cover says why the ballot is hidden, and
the ballot comes back when the voter returns to the page.

A capture started from another application's window, such as a clipping tool that the voter
clicks to start, takes the focus from the browser first, so it normally captures the cover. So
does anything that records or shares the screen while the voter is using another window. On
phones and tablets, the application switcher shows a snapshot of each application's last
screen. With the cover, the snapshot shows the cover instead of the ballot.

What it cannot do:

- A capture taken while the ballot is still on screen captures the ballot. Examples are a
  full-screen screenshot taken with a key press, a clipping tool that freezes the screen image
  before it takes the focus, and a recording that goes on after the voter returns to the page.
- The application switcher's snapshot is best effort. It shows the cover only if the browser
  paints the cover before the operating system takes the snapshot, which depends on the browser
  and the operating system.
- Anything else that takes the focus brings the cover up too: the browser's address bar, a
  notification the voter opens, or an assistive tool that runs in its own window. The voter
  gets the ballot back by returning to the page.

In a frame, such as the voter preview embedded in Election Architect, the cover and the return
reminder follow only whether the page is hidden. A frame loses the focus whenever the page
around it is used.

### Print block

With `warn-and-mask`:

- On the ballot and review screens, Ctrl+P (Cmd+P on macOS) does not open the print dialog.
  A reminder says that printing the ballot is not allowed.
- Printing those screens from the browser's menu prints only a line saying that printing the
  ballot is not allowed. Saving them as PDF through the print dialog gives the same line.

The audit screen still prints. Its ballot is discarded to be audited and can never be cast, so
the printout is no proof of how the voter voted.

What it cannot do: it covers the browser's print function. It does not stop a screenshot or a
photo of the screen from being printed later, and it does not cover other ways of copying the
page, such as saving it from the browser's menu or using extensions.

### Clipboard overwrite after PrintScreen

With `warn-and-mask`, after a PrintScreen key press on the ballot or review screen, the page
empties the clipboard, removing the screenshot that the operating system may have put there.

What it cannot do: it is best effort. It works only where the browser passes the key press to
the page and lets the page write to the clipboard. It does not remove a screenshot that the
operating system saved as a file, one kept in the operating system's clipboard history, or one
placed on the clipboard after the page emptied it, such as by a clipping tool that waits for
the voter to select an area.

### Texts

The texts are translated into every language of the Voting Portal. They can be replaced per
language in the event's
[Localization](./02-election-event/04-election_management_election-event_localization.md) tab,
with the **Voting portal** scope and these keys:

| Key                                      | Where                             | English text                                                                                             |
| ---------------------------------------- | --------------------------------- | -------------------------------------------------------------------------------------------------------- |
| `captureProtection.notice.title`         | Notice, heading                   | Your ballot is secret                                                                                    |
| `captureProtection.notice.text`          | Notice                            | Don't take screenshots, screen recordings, photos or prints of your ballot, and don't show it to anyone. |
| `captureProtection.reminders.screenshot` | Reminder after PrintScreen        | Please don't take screenshots of your ballot. It's secret: don't capture it or show it to anyone.        |
| `captureProtection.reminders.return`     | Reminder on returning to the page | Welcome back. Remember that your ballot is secret: don't capture it, photograph it or show it to anyone. |
| `captureProtection.reminders.print`      | Reminder after Ctrl+P or Cmd+P    | Printing your ballot isn't allowed. It's secret: don't capture it or show it to anyone.                  |
| `captureProtection.close`                | Reminder, close button            | Close                                                                                                    |
| `captureProtection.watermark`            | Watermark                         | Secret ballot · do not capture                                                                           |
| `captureProtection.cover.title`          | Cover, heading                    | Your ballot is hidden                                                                                    |
| `captureProtection.cover.text`           | Cover                             | It stays hidden while this window isn't in use, and shows again when you come back.                      |
| `captureProtection.printBlocked`         | Printed page                      | Printing the ballot isn't allowed.                                                                       |

---

## Remaining risks and what reduces them

A web page runs inside the browser, and the browser runs inside the operating system. The
Voting Portal controls only what happens inside its own pages. It has no control over:

- screenshots and screen recordings made by the operating system or by other applications,
  including software installed on the voter's device with or without the voter's knowledge;
- a photo or video of the screen taken with a second device, such as another phone;
- remote-desktop, screen-sharing and remote-assistance tools that run outside the browser;
- browser extensions and developer tools, which can read and copy the page;
- browsers that ignore the `Permissions-Policy` header;
- the deterrents themselves, which run in the voter's browser and can be removed by whoever
  controls it;
- someone watching the voter in person.

With every control on, a voter who wants a record of their ballot can still make one. The
deterrents remind the voter and stop some incidental captures, such as one taken while the
window is not in use, or a printout. They do not make a deliberate capture harder.

The review screen shows the Ballot ID above the selections, so a capture of it links them to a
ballot in the ballot box. Setting the election's **Audit Button Display Options** to **Not
Show** hides it, and also turns off voter audit.

Measures outside the Voting Portal reduce these risks:

- **Managed devices and kiosk mode.** Where voters use devices that the election authority
  provides or manages, the operating system can block capture. On Android, a kiosk application
  can set the secure-window flag on the window that shows the portal, which keeps it out of
  screenshots, screen recordings and the application switcher, and a device-management policy
  can disable screen capture on the whole device. Some other platforms offer comparable
  device-management settings.
- **In-person voting rules.** Where voters vote at supervised locations, rules on phones and
  cameras at the voting booth address the second-device capture that no software can stop.
- **Voter information.** Telling voters before the election that the ballot is secret, and
  what the rules on showing a ballot are, supports the notice that the portal shows.

## Why the watermark does not identify the voter

A watermark that carries the viewer's identity is a common way to trace leaked documents. On a
ballot it would work the other way. A capture showing the voter's name, an identifier, the
Ballot ID or a session reference proves that the image comes from that voter's ballot, which
makes it better evidence for whoever is buying or coercing the vote. The secrecy of the vote
depends on voters being unable to prove how they voted, so the watermark only states the rule,
and it is the same for every voter. The watermark does not hide the Ballot ID that the review
screen shows: see [remaining risks](#remaining-risks-and-what-reduces-them).

## Why there is no monitoring

The portal reports and counts nothing about capture events. A report from the voter's browser
could identify the voter, and the events are weak evidence.

## Accessibility

- The notice is part of the page: a screen reader reaches it in reading order, without
  interrupting the voter.
- A reminder is announced by screen readers when it appears. The reminder on returning to the
  page is a status announcement, read without interrupting the voter; it doesn't take the
  focus and closes by itself after two seconds. The reminders after PrintScreen and after
  Ctrl+P (Cmd+P) stay until the voter closes them, with the close button or the Escape key; a
  click elsewhere on the page does not close them.
- The watermark is hidden from assistive technology, so screen readers do not read it out on
  every screen. It does not take pointer input or the keyboard focus.
- The cover follows the focus of the browser window. An assistive tool that opens its own
  window and takes the focus also brings the cover up, and returning to the page removes it.
  Where voters rely on such tools, `warn` keeps the notice, the reminders and the watermark
  without the cover.
