# Testing with Mod Organizer 2

The tools read the game's `Data` folder, so running them from Mod Organizer 2
(MO2) shows your mod setup as the game would see it. MO2's virtual file
system overlays every enabled mod on `Data`, and the profile's `plugins.txt`
and INI files are used for the load order and archive list.

## Setup

1. Unzip the Windows tools (`meshview.exe`, `fnvtool.exe` and the others)
   into a folder outside `mods`, for example `<MO2 folder>\tools\fnv-rewritten`.
2. In MO2, open **Executables** (the gear menu), add an executable, and set:
   - **Binary**: the path of `meshview.exe`
   - **Start in**: the same folder
   - **Arguments**, for example:

     ```text
     --data "<game folder>\Data" --exterior -18 0 --radius 3 --hour 10 --eye -72400 -600 8700 --look 55 8
     ```

     This opens Goodsprings at 10:00 in fly mode. See `meshview`'s help at
     the top of `crates/meshview/src/main.rs` for every option.
3. Pick it from MO2's executable list and press **Run**.

## Notes

- Pass the real game `Data` folder; MO2 overlays the mods on it.
- MO2 closes the tool's console when it exits. Messages are also written to
  `meshview.log` next to `meshview.exe`.
- Edit MO2's executables from inside MO2, or with MO2 closed: MO2 rewrites
  `ModOrganizer.ini` when it exits.
