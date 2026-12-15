# Privacy

Last updated 15 December 2026. Covers dingbat.gg and the dingbat app for iPhone and iPad.

dingbat has no accounts of its own, no ads and no analytics, and it does not track you. Your games and saves stay on your device unless you use one of the optional features below.

## On your device

Games, saves, save states, cheats and settings are kept in your browser's storage for dingbat.gg, or in the app's own storage. Deleting the app, or clearing the site's data, deletes them. Screenshots and clips go where you save or share them.

A bug report is a file that you save and send yourself. dingbat does not send it anywhere.

## Opening dingbat

The site is hosted by GitHub, which receives your IP address when you visit; see [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement). The site and the app also fetch announcements from dingbat.gg.

The site asks dingbat's own server, `signal.dingbat.gg`, whether Google sign-in is available. That request carries nothing about you beyond the IP address every request has.

## Google Drive sync (optional)

If you sign in with Google, dingbat asks for two things:

- **A hidden folder in your Drive that only dingbat uses.** dingbat cannot see your other files.
- **Your email address,** to show which account is signed in. It is kept on your device.

dingbat then copies these to that folder, so your other devices can fetch them: your games, saves, save states, the last picture from each game, your library list, and your save webhook address if you set one. Nintendo DS games and their saves are not copied. The files sit in your Google account. dingbat's developer cannot see them.

Signing in, and staying signed in, passes Google's sign-in codes and tokens through `signal.dingbat.gg`. The server hands them on and does not store them. Your device keeps the tokens.

To stop, sign out in dingbat. "Sign Out Everywhere" also withdraws dingbat's access to your Google account. Signing out does not delete what is in Drive: to delete it, open Google Drive's settings on the web, choose Manage apps, find dingbat, and delete its hidden app data.

dingbat's use of information received from Google APIs follows the [Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy), including the Limited Use requirements.

## Online link cable (optional)

To find your friend, both devices send the room code to `signal.dingbat.gg`, which passes connection details, including IP addresses, between them. It keeps these in memory only while it needs them and writes no record of them. Your device also asks a Google server (`stun.l.google.com`) for its own public address, so Google sees your IP address.

After that, the two devices talk directly. **Anyone who enters your room code can connect to you,** and these go to their device:

- your IP address;
- the name of your game, and whether you are a Supporter;
- your button presses and your game's current state, which includes your save;
- **your whole game file,** if you are playing different games, you both agree to connect, and they do not already have it.

Their device keeps that game file so that you can reconnect without sending it again. Once two hours have passed since the last link that used it, dingbat deletes it the next time it opens or links. Your device does the same with theirs. It is never added to the library or copied to Drive.

## Save webhook (optional)

If you enter a web address in Settings, dingbat sends your save file there each time a game saves, with the game's name and the time. Whoever runs that address decides what happens to it.

## Purchases

Apple handles purchases in the app. dingbat learns only whether you are a Supporter, never your payment details.

## Camera, microphone and motion

dingbat uses these only for games that need them, with your permission. Nothing is sent to dingbat's developer. What a game captures can end up in its save, like a Game Boy Camera photo, and goes wherever that save goes.

## Children

dingbat is not directed at children under 13, and its developer does not collect personal information from anyone through it.

## Changes and contact

Changes are posted on this page with a new date. Ask questions at [github.com/mattrbeck/dingbat/issues](https://github.com/mattrbeck/dingbat/issues). Issues there are public.
