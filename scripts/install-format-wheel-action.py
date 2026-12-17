#!/usr/bin/env python3
"""Install the Dmon Thunar action alongside any existing custom actions."""
from pathlib import Path
import os
import re
import stat
import sys
import tempfile
from xml.etree import ElementTree as ET

config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
path = config / "Thunar/uca.xml"
action_id = "org.dmon.FormatWheel"
text = path.read_text() if path.exists() else '<?xml version="1.0" encoding="UTF-8"?>\n<actions>\n</actions>\n'
root = ET.fromstring(text)
if root.tag != "actions":
    sys.exit(f"Unexpected Thunar actions file: {path}")
extensions = "png jpg jpeg webp gif bmp tif tiff ico pdf doc docx odt rtf mp3 wav flac ogg oga opus m4a aac mp4 mkv webm mov avi m4v ogv".split()
action = ET.Element("action")
for key, value in {
    "icon": "document-export",
    "name": "Convert with Dmon Format Wheel",
    "unique-id": action_id,
    "command": "dmon format-wheel -- %F",
    "description": "Convert the selected files to a different format",
    "patterns": ";".join(f"*.{ext}" for ext in extensions + [ext.upper() for ext in extensions]),
}.items():
    ET.SubElement(action, key).text = value
for kind in ("image-files", "audio-files", "video-files", "other-files"):
    ET.SubElement(action, kind)
ET.indent(action, space="\t")
managed = next((node for node in root.findall("action") if node.findtext("unique-id") == action_id), None)
if managed is not None:
    patterns = action.findtext("patterns")
    if managed.findtext("patterns") == patterns:
        sys.exit(0)
    for entry in re.finditer(r"<action\b[^>]*>.*?</action\s*>", text, re.DOTALL):
        if ET.fromstring(entry.group()).findtext("unique-id") == action_id:
            updated = re.sub(r"<patterns>[^<]*</patterns>", f"<patterns>{patterns}</patterns>", entry.group())
            content = text[:entry.start()] + updated + text[entry.end():]
            break
    else:
        sys.exit(f"Could not update the Dmon action in {path}")
else:
    offset = text.rfind("</actions>")
    if offset < 0:
        text, offset = "<actions>\n</actions>\n", len("<actions>\n")
    content = text[:offset] + ET.tostring(action, encoding="unicode") + "\n" + text[offset:]
path.parent.mkdir(parents=True, exist_ok=True)
with tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=path.parent, prefix=".uca-", delete=False) as file:
    staged = Path(file.name)
    try:
        if path.exists():
            os.fchmod(file.fileno(), stat.S_IMODE(path.stat().st_mode))
        file.write(content)
        file.flush()
        staged.replace(path)
    finally:
        staged.unlink(missing_ok=True)
