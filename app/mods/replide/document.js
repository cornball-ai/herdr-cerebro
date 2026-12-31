// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

export function machine(address) {
  const match = /^(?:([^/]+)\/)?t[a-z0-9]+$/i.exec(address || "");
  if (!match) throw Error("Select a console before opening a file.");
  return match[1] || null;
}

export function absolute(name, folder, home) {
  if (!name || /[\x00-\x1f\x7f]/.test(name)) throw Error("Enter a file name.");
  if (name === "~" || name.startsWith("~/")) {
    if (!home) throw Error("Home folder is unavailable.");
    return home + name.slice(1);
  }
  if (name.startsWith("/")) return name;
  if (!folder?.startsWith("/")) throw Error("Enter an absolute path.");
  return (folder.endsWith("/") ? folder : folder + "/") + name;
}

// Keep the exact bytes as the write precondition. The editor works in LF.
export function documentFor(path = "", raw = "", on = null) {
  if (raw.includes("\0")) throw Error("Choose a UTF-8 text file.");
  const bom = raw.startsWith("\uFEFF") ? "\uFEFF" : "";
  const source = raw.slice(bom.length);
  const crlf = source.includes("\r\n");
  const text = source.replace(/\r\n/g, "\n");
  if (text.includes("\r") || (crlf && /(^|[^\r])\n/.test(source))) {
    throw Error("This file has unsupported or mixed line endings.");
  }
  return {path, raw, text, crlf, bom, on};
}

export function encoded(doc, text) {
  const lf = text.replace(/\r\n/g, "\n");
  return doc.bom + (doc.crlf ? lf.replace(/\n/g, "\r\n") : lf);
}

export function decision(mode, path, current, dirty, disk, on = null) {
  if (mode === "open") {
    if (disk === null) throw Error("File not found. Check the path.");
    return dirty ? "discard" : "open";
  }
  if (current.path === path && current.on === on) {
    if (disk !== current.raw) throw Error("File changed on disk. Choose a different name.");
    return "save";
  }
  return disk === null ? "save" : "replace";
}
