# Dmon Jarvis

Dmon Jarvis brings OpenUltron's [animated orb and icon](../apps/dmon-jarvis/orb/SOURCE.md) to Dmon's Wayland desktop. It uses the existing LocalMind JARVIS conversation, Ollama backend, Whisper transcription, and Piper speech.

## Setup

Install or update [LocalMind JARVIS](https://github.com/ravindran-dev/localmind) to a version with the `voice listen`, `voice say`, and `ask --agent` commands. Set up the local voice models and check that the microphone and playback tools are available.

```sh
@jarvis voice setup
@jarvis voice status
```

Have Ollama running with a chat model installed. Press **Super+A** or **Super+Alt+J** in Sway to open or close the orb. You can also open **Dmon Jarvis** from the application menu.

For more accurate desktop transcription, run `@jarvis voice setup --accurate` once. Jarvis will use the downloaded Whisper Small model locally. Right-click the orb and choose **Microphone** to select your input. On Dmon systems with **Dmon Voice Mic**, you can select that filtered input for Jarvis alone.

## Use the assistant

- Click the orb and speak. A short pause ends dictation, or you can click the orb again to send the recording immediately. The orb changes animation as Jarvis listens, thinks, and speaks.
- Right-click the orb to enable **Wake word**. Say “Jarvis” or “Ultron” followed by a question. After a voice reply, the orb listens for a follow-up for up to six seconds, then goes back to waiting for the wake word.
- Say “stop” while Jarvis is speaking to cut the audio. The reply stays in chat. Click the orb while it’s speaking to interrupt and start talking again.
- Choose **Open chat** from the orb menu to type or read a reply. When **Speak replies** is off, Jarvis opens chat to show the response.
- Say “Open Firefox”, “Open the browser”, or “Could you open the file manager?” to launch apps directly through the desktop session. Say “lock screen” to use Dmon Lock. Shutdown and restart require clicking the confirmation button.
- Press **Esc** to close Jarvis. Closing ends its microphone, reply, and speech processes, unloads the model used for the reply when idle, and stops an idle LocalMind backend launched by the orb. Dmon Lock also closes Jarvis. Wake-word listening resumes whenever the orb opens.

The orb remembers your wake and speech settings. When it opens, it starts warming the selected Qwen model while you get ready to speak. Regular replies stream to the orb, and Piper’s Ryan voice prepares the next sentence during playback. Microphone audio stays on the device.

## Let Jarvis do things

Every request goes to LocalMind’s task agent, which answers questions directly and uses tools for files, apps, windows and system checks. It runs on the local Qwen model.

- Try “Find my resume”, “Sort the PDFs in my downloads into Documents”, “Close the Firefox window”, or “How much disk space is left?”
- Before it changes a file, runs a command or closes a window, the orb shows the exact action with **Allow** and **Cancel**. **Allow all like this** covers further file changes of that kind for the current task. Approval needs a click because a spoken “yes” can be misheard.
- Say “Undo that” to reverse the last task’s file changes.
- Say “Save this as my morning routine”, then “Run my morning routine” to repeat a task without loading the model.

### Have a conversation

After you say “Jarvis” and speak, the conversation stays open, so you don’t need the wake word again. This works when **Speak replies** is on.

- Talk over Jarvis at any time. It goes quiet and answers what you said. A “yeah” or “mm-hmm” doesn’t interrupt it.
- Say “hold on” to pause it and “go on” to continue.
- With friends around, say “Jarvis, join us”. It follows the discussion and answers when someone says its name. Say “Jarvis, leave us” to go back. What it overhears isn’t saved.
- Say “that’s all”, click the orb while it’s listening, or stay quiet for 25 seconds to end the conversation.

Jarvis can’t tell voices apart, so anyone in the room can ask it things. Approvals still need a click.

### Let Jarvis use your apps

- Try “In Firefox, open the downloads page” or “Show me where to change the volume”. Jarvis rings each control before using it. When you ask where something is, it points and leaves the click to you.
- Jarvis asks once before using an app, and again before anything named like send, buy, delete or save.
- To correct it, type in the chat box while it works. With **Wake word** on, you can also say “Jarvis, use the other tab”.
- To stop, press **Esc** twice quickly, click **Stop**, or say “Jarvis, stop”.
- It won’t use terminals, password fields or password managers, or do anything while the screen is locked.

Right-click the orb to change these:

- **Voice:** Jarvis is crisp with an azure orb, Ultron is deep and metallic with a red orb, and Natural is the plain Piper voice. All three are effects on the local Piper voice. The orb moves with the loudness of each word.
- **Brain:** Full uses Qwen 4B and is the most reliable at tasks. Light uses Qwen 2B, which needs less GPU memory and makes more mistakes.

## Administrator terminal

Say “open administrator terminal” or choose **Administrator terminal…** from the orb menu. Click **Open terminal** to launch a root shell through `sudo` in Kitty or Foot. Enter your password in that terminal. The orb and Hydrogen continue to run under your normal desktop account.

## Work with Hydrogen

Right-click the orb and choose **Choose Hydrogen project** to set the working folder. Say “Use Hydrogen to review this project's README” or choose **Ask Hydrogen** and type the task after `/work`. Jarvis sends that request to the installed Antigravity CLI with Gemini 4 Hydrogen Medium. Hydrogen uses Antigravity’s project permissions for reading and editing files, and its usage counts against the Antigravity account.

Register the desktop tools with Antigravity and allow `mcp(dmon-jarvis/open_file)` and `mcp(dmon-jarvis/open_app)` in its CLI permissions.

```sh
agy mcp add dmon-jarvis "$(command -v dmon-jarvis)" --mcp
```

The MCP server opens visible home-directory files and folders through their default handlers and launches installed desktop apps by name. Ordinary Jarvis voice and text requests can run offline.
