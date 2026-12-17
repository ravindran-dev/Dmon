# Dmon Command Hub

Click the Dmon monogram at the left of Dmon Panel, tap **Left Super**, or press **Super+Space**. Use the same shortcut, press **Escape**, or click outside the menu to dismiss it. **Super+D** opens the dedicated Dmon Launch picker.

Type to search visible desktop entries, Dmon settings, and system actions. **Up/Down** select a result, **Enter** opens it, and **Tab** moves through the available controls. Use **/** to return to search. Only a selected desktop entry or registered Dmon action can launch.

Use the star beside a search result to pin or unpin it. The grid icon in the pinned section opens the pin editor. Its arrow buttons reorder pins and the recent-app switch enables a local list of launches made from the Hub. Recent apps are off by default.

- Pins, the recent-app preference and the power confirmation preference live in `$XDG_CONFIG_HOME/dmon/hub.json`.
- When recent apps are enabled, the Hub stores its latest launches in `$XDG_STATE_HOME/dmon/hub-recent.json`.
- Restart and shutdown ask for confirmation unless `confirm_power` is set to `false`. Actions use Dmon Lock, Sway IPC or systemd-logind through `systemctl`.
- Change the shortcut in Sway's `APP LAUNCHER` section. The same launcher accepts `hub --output CONNECTOR` to target a specific output, such as `eDP-1`. Without an output argument, the Hub uses the focused Sway output.
- The native panel button uses Waybar's multiple-image module. The overlay uses GTK 3 and gtk-layer-shell, and adapts to the selected output's logical dimensions. The Hub follows `dmon motion reduced` and `dmon motion off`.
- Drop image, document, audio, or video files onto the Dmon logo in Waybar. The Format Wheel opens with the files loaded. Select a format to save converted copies beside the originals.

The normal Dmon installer installs the Hub with the other panel components. The Hub starts on demand and exits when dismissed.
