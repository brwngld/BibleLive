/** Global (system-wide) shortcuts, shown under Menu → Keyboard
 *  shortcuts. Registered in src-tauri/src/lib.rs. */
export const HOTKEYS: [string, string][] = [
  ["Ctrl+Alt+1…5", "Select the active display"],
  ["Ctrl+Alt+→ / ←", "Next / previous verse or stanza on the active display"],
  ["Ctrl+Alt+B", "Blank / unblank the active display"],
  ["← / → (in output)", "Step that display's verses"],
  ["1…9, C (in Live Service or output)", "Jump to that verse of the song, or to the chorus"],
  ["← / → (in Live Service)", "Step the active display"],
  ["Tab / Shift+Tab (in output)", "Cycle between open fullscreen outputs"],
  ["M (in output)", "Move this output to the next screen"],
  ["Esc (in output)", "Close a fullscreen output"],
  ["Ctrl+1…5 (main window)", "Switch between the app pages"],
];
