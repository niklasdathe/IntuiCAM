# SpaceMouse

A 3Dconnexion SpaceMouse moves the 3D views of the desktop app: the part (Part tab) and the
machine (Toolpaths tab, 3D). Plug it in before or after the start; the top bar then says
**SpaceMouse**. The view moves as if the cap were the part:

| Cap | View |
|---|---|
| push left, right, up, down | the part goes there |
| pull towards you, push away | closer, farther |
| twist | turns about its upright |
| tilt forwards, backwards | tilts |
| tilt sideways | nothing: the spindle stays level |
| Fit button (the right one of two) | shows everything again |

It works while IntuiCAM's window has the focus, and without 3Dconnexion's driver: the app
reads the device itself (`intuicam-app::spacemouse`, axes as in the USB HID Usage Tables,
§4.2).

## Linux

Linux lets only root read the device until a rule allows it. The top bar then says
**SpaceMouse: no access**. Put this into `/etc/udev/rules.d/70-spacemouse.rules`:

```
KERNEL=="hidraw*", ATTRS{idVendor}=="256f", TAG+="uaccess"
KERNEL=="hidraw*", ATTRS{idVendor}=="046d", ATTRS{idProduct}=="c62[1-9b]", TAG+="uaccess"
```

Then run `sudo udevadm control --reload-rules && sudo udevadm trigger` and plug the device in
again. The second line is for older devices, which carry Logitech's number.

## Not tried yet

No device was at hand when this was written: the tests feed the app reports as two other
programs read them (Open CASCADE and PySpaceMouse). To be tried with a real one: the speeds,
the directions, the Linux rule, and how the app gets on with 3Dconnexion's own driver, which may
turn the cap into scrolling at the same time. The browser version does not read the device.
