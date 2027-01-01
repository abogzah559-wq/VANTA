# Privacy

VANTA has no account and no telemetry. This page lists every connection
it makes and what it keeps on your PC.

## Connections

General → About lists the services VANTA connects to, each with a switch.

| Service | When | What is sent |
|---|---|---|
| GitHub (`github.com`, `api.github.com`) | Once a day, to look for a new version, and when VANTA downloads one. Never while a game is in front | The request only |
| [Open-Meteo](https://open-meteo.com) (`api.open-meteo.com`, `geocoding-api.open-meteo.com`) | While the weather shows. The weather is off until you turn it on | Your chosen place, rounded to about a kilometre, or the name you search for |
| [Iconify](https://iconify.design) (`api.iconify.design`) | When you use the icon library | The words you search for and the names of the icons you see or use |
| [Discord](https://discord.com) (`discord.com`, `cdn.discordapp.com`) | Only once you connect it in Island: to sign you in, and for the pictures of the people in your call | Your Discord application's ID and secret and your sign-in, and the addresses of the pictures |

Like every web server, these services also see your IP address.

Two more connections depend on you:

- **Calendar link.** If you add a link to a calendar in the widgets panel, VANTA
  reads it while the panel is open. Only `https` links are accepted.
- **Connection test.** The test in Device health sends ten pings to your router
  and ten to `1.1.1.1`, only when you start it.

Links that you click open in your browser.

## Discord

The island's Discord page is off until you connect it with a Discord application
of your own. VANTA then talks to the Discord app on your PC, and to Discord's
servers to sign you in and for people's pictures.

- It can see the people in your voice channel, who is speaking, your mute and
  deafen state, and the notifications that Discord shows you.
- The sign-in and your application's secret are kept in Windows Credential
  Manager, not in VANTA's settings or log.
- Disconnect in VANTA to remove the sign-in from your PC.

## What stays on your PC

- **Settings and logs** are in `%APPDATA%\com.vanta.app`. The logs never take
  more than 2 MB.
- **Microphone sound** is processed on your PC and is not saved. "Record and
  compare" keeps ten seconds in memory, only when you use it.
- **Clips, recordings and screenshots** stay in the folder you chose. VANTA does
  not upload them.
- **Clipboard history** is optional. It is kept in memory only, and it is gone
  when you turn it off or close VANTA. Items that a password manager marks as
  private are not read.
- **Screen time** is optional. VANTA keeps seven days of it.

## Reports

VANTA makes a report only when you ask for one in General → Diagnostics. It is a
ZIP file with the logs, the settings and the features of your Windows version.
Your name, your PC's name and your folders are removed. VANTA does not send it.
You decide who gets it.
