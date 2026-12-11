# Siriel 3.5 — ESP32-S31 Korvo-1 firmware

Siriel 3.5 is a from-scratch Rust port of the classic DOS game *Siriel 3.5*
(the same engine code runs on desktop and on the microcontroller). This
firmware targets the **ESP32-S31 Korvo-1** board with its 800x480 RGB LCD
panel and takes input from a **USB keyboard**.

## What gets flashed

| Address   | Part            | Contents                                        |
|-----------|-----------------|-------------------------------------------------|
| `0x02000` | `bootloader.bin`| ESP32-S31 second-stage bootloader (S31 boots from 0x2000) |
| `0x08000` | `partition-table.bin` | Partition table (factory app @ 0x10000)  |
| `0x10000` | `app.bin`       | The Siriel engine firmware (no_std Rust)        |
| `0x400000`| `data.bin`      | Game data: MAIN.DAT + SIRIEL35.DAT (2 MB)       |

The data partition (last part) holds the game assets — palettes, fonts,
sprites, level maps. It is required on a fresh board; re-flashing it on every
update is harmless (the data survives app-only re-flashes, but the one-click
flow always writes all four parts).

## After flashing

The board reboots into the game automatically:

1. The intro menu appears (Siriel 3.5 logo + menu).
2. Navigate with the **USB keyboard**: arrow keys, Enter to select, Esc to
   go back. A keyboard must be plugged into the board's USB host port.
3. Choose **Game** → pick a level → play. Win/lose screens are
   engine-owned dialogs.

The serial console (115200 baud) prints boot marks and a periodic loop
heartbeat — useful to confirm the firmware is alive.

## Troubleshooting

- **Panel stays black**: watch the serial console for the `BOOT-MARK:` /
  `MENU READY` / `LOOP:` lines. If nothing appears, hold BOOT while resetting
  to enter the download mode and re-flash. A corrupt app image shows
  `Checksum failed → Factory app partition is not bootable` in the boot log —
  re-flash and make sure every part completes.
- **No keyboard response**: the game reads a USB HID keyboard through the
  board's USB host port; try another keyboard (some hub-connected keyboards
  need more power than the board supplies).
- **Bricked board**: flash `siriel-merged.bin` (single file @ `0x0`) from the
  same page's image directory, or use `esptool.py`/`espflash` with the parts
  above.

## Source & builds

- Source: https://github.com/georgik/siriel (`siriel-embedded/`)
- CI: `.github/workflows/deploy-s31-launchpad.yml` builds the firmware and
  refreshes the images behind this config on every engine change.