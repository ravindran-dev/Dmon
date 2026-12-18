# Dmon Jarvis

Dmon Jarvis brings OpenUltron's [animated orb and icon](../apps/dmon-jarvis/orb/SOURCE.md) to Dmon's Wayland desktop. It uses the existing LocalMind JARVIS conversation, Ollama backend, Whisper transcription, and Piper speech.

## Setup

Install or update [LocalMind JARVIS](https://github.com/ravindran-dev/localmind) to a version with the `voice listen`, `voice say`, and `ask --shared` commands. Set up the local voice models and check that the microphone and playback tools are available.

```sh
@jarvis voice setup
@jarvis voice status
```

Have Ollama running with a chat model installed. Open **Dmon Jarvis** from the application menu, press **Super+J** in Sway, or run `dmon-jarvis`.

## Use the assistant

- Click the orb and speak. A short pause ends dictation, or you can click the orb again to send the recording immediately. The orb changes animation as Jarvis listens, thinks, and speaks.
- Right-click the orb to enable **Wake on “Jarvis”**. Say “Jarvis, what can you do?” or say “Jarvis” and then ask a question when the status reads **Listening…**.
- Choose **Open chat** from the orb menu to type or read a reply. Switch off **Speak replies** from that same menu for silent responses.
- Say “Open Firefox” to launch an installed app by its app-menu name. Say “lock screen” to use Dmon Lock. Shutdown and restart require clicking the confirmation button.
- Press **Esc** to close the overlay and release the microphone. Dmon Lock also closes the overlay. Once enabled, wake-word listening resumes whenever the orb opens.

The orb remembers your wake and speech settings. Regular replies stream from LocalMind’s fast local model and use Piper’s Ryan voice when installed. Microphone audio stays on the device.

## Work with Hydrogen

Right-click the orb and choose **Choose Hydrogen project** to set the working folder. Say “Use Hydrogen to review this project's README” or choose **Ask Hydrogen** and type the task after `/work`. Jarvis sends that request to the installed Antigravity CLI with Gemini 4 Hydrogen Medium. Hydrogen uses Antigravity’s project permissions for reading and editing files, and its usage counts against the Antigravity account.

Register the desktop tools with Antigravity and allow `mcp(dmon-jarvis/open_file)` and `mcp(dmon-jarvis/open_app)` in its CLI permissions.

```sh
agy mcp add dmon-jarvis "$(command -v dmon-jarvis)" --mcp
```

The MCP server opens visible home-directory files and folders through their default handlers and launches installed desktop apps by name. Ordinary Jarvis voice and text requests can run offline.
