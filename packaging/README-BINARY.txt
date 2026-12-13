IntuiCAM - prebuilt binaries
============================

EXPERIMENTAL, PRE-RELEASE SOFTWARE, PROVIDED STRICTLY "AS IS", without
warranty of any kind, express or implied. CNC turning and metal cutting
involve serious hazards. Do not run generated G-code on a physical machine
without independent simulation, dry-run verification and operator
supervision. Read the "Safety and Disclaimer" section of README.md.

Contents
  intuicam-app   desktop application (GUI)
  intuicam       command-line tool

Run
  GUI:  start intuicam-app (macOS: open IntuiCAM.app)
  CLI:  intuicam --version
        intuicam plan part.step -o part.nc

Linux runtime libraries
  gtk3, xkbcommon (with xkbcommon-x11 on X11), wayland or X11, and a Vulkan or OpenGL driver.
  Debian/Ubuntu: sudo apt install libgtk-3-0 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 mesa-vulkan-drivers

Unsigned builds
  The macOS and Windows builds are not code-signed, so Gatekeeper
  (macOS) or SmartScreen (Windows) will warn on first start.
  macOS:   right-click IntuiCAM.app > Open, or run
             xattr -dr com.apple.quarantine IntuiCAM.app intuicam intuicam-app
  Windows: SmartScreen > More info > Run anyway.

Licence: proprietary, all rights reserved (LICENSE, THIRD_PARTY_NOTICES.md).
  The open-source crates built into the binaries keep their own licences;
  their texts and copyright notices are in THIRD_PARTY_LICENSES.html.
