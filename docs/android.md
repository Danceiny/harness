# Android app

[简体中文](android.zh-CN.md)

A preview, built from source. There is no download and no store entry.

The app is the [desktop app](desktop.md) on your phone: what waits for your decision, what is really done, the
evidence behind it, and where the next agent starts. You can approve once or deny from it. It talks straight to the
desktop app on your computer. There is no server in between and no account.

## What you need

- Android 11 or later.
- The desktop app, open on the computer where harness runs. Closing it ends the connection.
- A phone that can reach the computer: the same Wi-Fi, or a VPN that joins them. If the computer has a firewall, it
  has to let in TCP port 47600.

## Build and install

You need the Android SDK (Android Studio brings it) and a phone with USB debugging on. From a checkout of `main` (release tags
leave the app out):

```bash
cd apps/android && ./gradlew installDebug
```

## Pair

1. In the desktop app, press **Phone**, then **Pair a phone**.
2. In the phone app, press **Scan the code**. Or open **Type it instead** and type the address and the code.

A code is good for five minutes and one phone. **Remove** in the desktop app, or **Disconnect** on the phone, ends the
pairing. The computer listens only while a pairing is open or a phone is paired.

If you join the two over a VPN, type the computer's address there: the code on the screen names the local network's.

## Allow the buttons

Until you allow it, the app copies the sentence for you to send. To approve and deny with a button, run this once, in
your own terminal on the computer and not through an agent:

```bash
harness auth channel phone
```

It is separate from the desktop app's own buttons, and the record says which of the two answered. The rules are the
[same](desktop.md#allow-the-buttons), and one is added: before an approval leaves the phone, you pass its screen lock.
A phone without a screen lock cannot approve. `harness auth channel phone --remove` takes it back.

## Notifications

While the app is closed it looks every 15 minutes, and less often while the phone sleeps: that is as often as Android
lets an app look without a push service. A notification says how many requests wait and names the newest. It has no
button to approve with. To hear at once, set up [`[notify]`](configuration.md).

## What it rests on

- **The connection** is TLS 1.3. In pairing, both sides prove that they know the code, over the certificate they see,
  and the code itself is not sent. After that the phone accepts only that certificate.
- **The phone** keeps its token in the app's private storage and out of backups. The computer keeps only a digest of
  it, in `phones.json` in the engineer's directory, which harness does not let an agent write.
- **The computer** refuses connections that come from itself, so a program there cannot pose as a phone.
- **What a paired phone can ask:** the board, a task's handoff, evidence in a task's folder, and your answer to a
  request. Nothing else. It does see command output, which may hold what you would not show.
- An agent that controls the computer's screen can press **Pair a phone** and read the code. If you give an agent
  control of your screen, do not allow the buttons.

## What was verified

| Where | What was run |
|---|---|
| Android 15 emulator, in CI | The app against the desktop app's real other end, with an example board: a wrong code, pairing, a red line, the screen lock refused and passed, a denial, a notification while closed, a restart, disconnecting |
| Linux | The phone's own connection code, from another network address, against the real desktop app, CLI and a scratch home: a red line approved and a request denied, both recorded as `channel:phone`; another certificate, a stranger's token and other questions refused; an approval refused when an agent had started the desktop app. The pages in Chromium at a phone's size |
| A real phone | Not run. Scanning with a camera was not run either: only the code's picture was read, by the same library |
