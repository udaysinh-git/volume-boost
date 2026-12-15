# Volume Boost

Tray app that turns Windows audio up past 100%, up to 400% (+12 dB).

Equalizer APO does the audio processing. The app writes `boost.txt` in Equalizer APO's config folder, and that file loads `boost_limiter.dll`, a small VST2 plugin in this repo. The plugin applies the gain and then a 2 ms look-ahead limiter with a -1 dBFS ceiling, so loud parts get pulled down instead of clipping. At 100% the plugin isn't loaded at all.

## Use

- Left-click the tray icon for the slider. Drag it, scroll over it, or use the arrow keys (Home = off, End = 400%).
- Right-click for presets, "Start with Windows", "Choose devices…" (Equalizer APO's Device Selector) and Quit.
- Quit sets the boost back to 100%. The level you pick is saved and comes back on the next start.

## Install

1. `choco install equalizerapo`, then tick your output devices in its Device Selector and reboot.
2. Get `VolumeBoost.exe`, `boost_limiter.dll` and `install.ps1` from the build artifact and run `install.ps1`. It asks for admin once to copy the plugin into `C:\Program Files\EqualizerAPO\VSTPlugins`, then installs the app to `%LOCALAPPDATA%\Programs\VolumeBoost`.

## Layout

- `app/`: the tray app (Win32 through `windows-sys`, no other runtime dependencies).
- `limiter/`: the VST2 plugin, written against the raw VST 2.4 ABI. 8 linked channels, so surround setups are limited together.
- `tools/make_icons.py`: draws the tray icons.

Builds run on GitHub Actions (`build` workflow, manual trigger).
