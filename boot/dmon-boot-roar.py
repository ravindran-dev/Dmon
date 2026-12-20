#!/usr/bin/python3
"""Play the Dmon boot cue over ALSA and trigger the Plymouth reveal."""

import argparse
import ctypes as C
import os
import re
import signal
import socket
import subprocess
import time
import wave
from contextlib import contextmanager
from pathlib import Path

SOUND = Path("/usr/share/dmon/boot-roar/dmon-roar.wav")
PLYMOUTH = "/usr/bin/plymouth"
CUE = "dmon:lion-reveal"


def ready():
    address = os.environ.get("NOTIFY_SOCKET")
    if address:
        if address.startswith("@"):
            address = "\0" + address[1:]
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as notify:
            notify.sendto(b"READY=1", address)


def playback_devices():
    if override := os.environ.get("DMON_BOOT_ROAR_PCM"):
        return [override]
    try:
        cards = Path("/proc/asound/pcm").read_text()
    except OSError:
        cards = ""
    analog = re.findall(r"(?im)^(\d+)-(\d+):[^\n]*(?:analog|speaker)[^\n]*playback", cards)
    return [f"plughw:{int(card)},{int(device)}" for card, device in analog] or ["default"]


def library():
    alsa = C.CDLL("libasound.so.2")
    handle = C.c_void_p
    alsa.snd_pcm_open.argtypes = [C.POINTER(handle), C.c_char_p, C.c_int, C.c_int]
    alsa.snd_pcm_set_params.argtypes = [handle, C.c_int, C.c_int, C.c_uint, C.c_uint, C.c_int, C.c_uint]
    alsa.snd_pcm_nonblock.argtypes = [handle, C.c_int]
    alsa.snd_pcm_writei.argtypes = [handle, C.c_void_p, C.c_ulong]
    alsa.snd_pcm_writei.restype = C.c_long
    alsa.snd_pcm_recover.argtypes = [handle, C.c_int, C.c_int]
    alsa.snd_pcm_drain.argtypes = [handle]
    alsa.snd_pcm_close.argtypes = [handle]
    alsa.snd_mixer_open.argtypes = [C.POINTER(handle), C.c_int]
    alsa.snd_mixer_attach.argtypes = [handle, C.c_char_p]
    alsa.snd_mixer_selem_register.argtypes = [handle, handle, handle]
    alsa.snd_mixer_load.argtypes = [handle]
    alsa.snd_mixer_close.argtypes = [handle]
    alsa.snd_mixer_first_elem.argtypes = [handle]
    alsa.snd_mixer_first_elem.restype = handle
    alsa.snd_mixer_elem_next.argtypes = [handle]
    alsa.snd_mixer_elem_next.restype = handle
    alsa.snd_mixer_selem_get_name.argtypes = [handle]
    alsa.snd_mixer_selem_get_name.restype = C.c_char_p
    alsa.snd_mixer_selem_has_playback_channel.argtypes = [handle, C.c_int]
    alsa.snd_mixer_selem_get_playback_switch.argtypes = [handle, C.c_int, C.POINTER(C.c_int)]
    alsa.snd_mixer_selem_set_playback_switch.argtypes = [handle, C.c_int, C.c_int]
    alsa.snd_mixer_selem_get_playback_volume.argtypes = [handle, C.c_int, C.POINTER(C.c_long)]
    alsa.snd_mixer_selem_set_playback_volume.argtypes = [handle, C.c_int, C.c_long]
    alsa.snd_mixer_selem_set_playback_dB.argtypes = [handle, C.c_int, C.c_long, C.c_int]
    return alsa


@contextmanager
def speaker_output(alsa, device):
    """Temporarily set the built-in speaker route before desktop audio starts."""
    hardware = re.fullmatch(r"(?:plug)?hw:(?:CARD=)?([\w-]+)(?:,(?:DEV=)?\d+)?", device)
    mixer = C.c_void_p()
    if not hardware or alsa.snd_mixer_open(C.byref(mixer), 0) < 0:
        yield
        return
    volumes, switches = [], []
    try:
        card = f"hw:{hardware[1]}".encode()
        if (alsa.snd_mixer_attach(mixer, card) < 0
                or alsa.snd_mixer_selem_register(mixer, None, None) < 0
                or alsa.snd_mixer_load(mixer) < 0):
            yield
            return
        controls = {}
        element = alsa.snd_mixer_first_elem(mixer)
        while element:
            controls.setdefault(alsa.snd_mixer_selem_get_name(element), element)
            element = alsa.snd_mixer_elem_next(element)
        if b"Speaker" in controls:
            for name, gain in ((b"Master", -600), (b"Speaker", -300), (b"Bass Speaker", -300)):
                if element := controls.get(name):
                    # Save both channels before changing a control. Joined
                    # stereo controls can change both on the first write.
                    for channel in (0, 1):
                        if not alsa.snd_mixer_selem_has_playback_channel(element, channel):
                            continue
                        volume, enabled = C.c_long(), C.c_int()
                        if alsa.snd_mixer_selem_get_playback_volume(element, channel, C.byref(volume)) == 0:
                            volumes.append((element, channel, volume.value, gain))
                        if alsa.snd_mixer_selem_get_playback_switch(element, channel, C.byref(enabled)) == 0:
                            switches.append((element, channel, enabled.value))
            for element, channel, _, gain in volumes:
                alsa.snd_mixer_selem_set_playback_dB(element, channel, gain, -1)
            for element, channel, _ in switches:
                alsa.snd_mixer_selem_set_playback_switch(element, channel, 1)
            muted = sum(not enabled for _, _, enabled in switches)
            print(f"Dmon boot roar: {device}, enabled speaker playback ({muted} muted channels at start).")
        yield
    finally:
        for element, channel, enabled in switches:
            alsa.snd_mixer_selem_set_playback_switch(element, channel, enabled)
        for element, channel, volume, _ in volumes:
            alsa.snd_mixer_selem_set_playback_volume(element, channel, volume)
        alsa.snd_mixer_close(mixer)


def open_pcm(alsa, rate):
    deadline = time.monotonic() + 0.6
    while True:
        for device in playback_devices():
            handle = C.c_void_p()
            # Playback, nonblocking open, S16_LE, interleaved mono.
            if alsa.snd_pcm_open(C.byref(handle), device.encode(), 0, 1) < 0:
                continue
            if alsa.snd_pcm_set_params(handle, 2, 3, 1, rate, 1, 70_000) == 0:
                alsa.snd_pcm_nonblock(handle, 0)
                return handle, device
            alsa.snd_pcm_close(handle)
        if time.monotonic() >= deadline:
            return None
        time.sleep(0.1)


def send_cue(*args):
    return subprocess.run(
        [PLYMOUTH, *args], timeout=0.4, check=False, capture_output=True,
    ).returncode == 0


def stop(_signum, _frame):
    raise SystemExit(0)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--test", action="store_true", help="play without sending a Plymouth cue")
    parser.add_argument("--wave", type=Path, default=SOUND)
    args = parser.parse_args()
    notified = False
    try:
        if not args.test and not send_cue("--ping"):
            return
        with wave.open(str(args.wave), "rb") as recording:
            if recording.getnchannels() != 1 or recording.getsampwidth() != 2:
                raise ValueError("Expected a 16-bit mono WAV")
            rate = recording.getframerate()
            frames = recording.getnframes()
            data = C.create_string_buffer(recording.readframes(frames))
        alsa = library()
        output = open_pcm(alsa, rate)
        if not output:
            print("Dmon boot roar: no available audio output.")
            return
        handle, device = output
        try:
            with speaker_output(alsa, device):
                if not args.test and not send_cue("display-message", f"--text={CUE}"):
                    return
                written = 0
                announced_after = int(rate * 0.66)
                while written < frames:
                    count = min(rate // 25, frames - written)
                    result = alsa.snd_pcm_writei(handle, C.byref(data, written * 2), count)
                    if result < 0:
                        if alsa.snd_pcm_recover(handle, result, 1) < 0:
                            print(f"Dmon boot roar: playback stopped after {written} frames.")
                            break
                        continue
                    if result == 0:
                        break
                    written += result
                    if not notified and written >= announced_after:
                        ready()
                        notified = True
                alsa.snd_pcm_drain(handle)
        finally:
            alsa.snd_pcm_close(handle)
    except (OSError, ValueError, wave.Error, subprocess.TimeoutExpired) as error:
        print(f"Dmon boot roar: {error}")
    finally:
        if not notified:
            ready()


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, stop)
    main()
