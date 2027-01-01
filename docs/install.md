# Install and remove VANTA

To build VANTA yourself, see [setup.md](setup.md).

## Before you start

You need 64-bit Windows 11, or Windows 10 version 2004 or later. There is no
runtime or framework to install.

## Download

Get `VANTA-Setup.exe` from the
[latest release](https://github.com/abogzah559-wq/VANTA/releases/latest).

### Check the file

Each release page has the SHA-256 of its setup file under "Checksum". Run this
in the folder with the download:

```powershell
Get-FileHash .\VANTA-Setup.exe -Algorithm SHA256
```

The two values must be the same. Upper and lower case do not matter. If they
differ, delete the file and download it again from the release page.

### "Windows protected your PC"

The setup file is not signed by a certificate authority, so Microsoft Defender
SmartScreen does not know who made it. It shows a blue window with the title
"Windows protected your PC".

1. Choose **More info**. The window now shows the file name and "Unknown
   publisher".
2. Choose **Run anyway**.

Your browser may also warn you when the download ends, for the same reason.

## Options

Choose **Options** in the setup window to change any of these.

| Option | Notes |
|---|---|
| Install for everyone | Windows asks for an administrator once |
| Install for only you | No administrator needed. Leaves out frame rates, the processor's temperature and the microphone |
| Processor temperature | Off at first. Installs the [PawnIO](https://pawnio.eu) driver, which reads the processor's temperature and power. Without it, those two readings stay empty |
| VANTA bar | Off at first. Uses the VANTA bar in place of the Windows taskbar from the first start |
| Microphone, Capture | Leave out a part you do not need |
| Desktop shortcut, Start with Windows | How you open VANTA |

You can turn on the driver and the bar later in VANTA's settings.

## Updates

VANTA looks for a new version on GitHub once a day, never while a game is in
front. It downloads a new version in the background, and installs it only when you
choose **Install now**. You can turn the daily check off in General, under
Updates.

## Remove VANTA

Open Windows Settings, then Apps, and remove VANTA. There are two choices:

- **Put Windows back as it was** undoes everything VANTA changed in Windows.
- **Keep my settings** is for when you plan to install VANTA again.

If you installed PawnIO, it stays, because other programs may use it. You can
remove it in the same list of apps.
