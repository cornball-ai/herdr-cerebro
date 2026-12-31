// Context arguments are passed as a vector, using the program's own CLI.
// A user's programs.json can declare contextArgs for another bot or wrapper.
const defaults = {
  claude: ["--append-system-prompt", "{context}"],
  codex: ["--", "{context}"],
  corteza: ["--initial-context", "{context}"],
};

export function contextArgs(agent, entry) {
  const args = entry?.contextArgs ?? defaults[agent.key];
  return Array.isArray(args) && args.every(x => typeof x === "string") &&
    args.includes("{context}") ? args : null;
}

export function launchArgs(agent, entry, machine, folder, context) {
  if (!agent?.installed || !agent.run?.length) throw new Error("Choose an installed agent.");
  const argv = [...agent.run];
  if (context.trim()) {
    const args = contextArgs(agent, entry);
    if (!args) throw new Error("Set contextArgs for this bot in programs.json to include context.");
    if (context.includes("\0") || encodeURIComponent(context).replace(/%../g, "x").length > 60000)
      throw new Error("Choose a shorter context (up to 60 KB).");
    argv.push(...args.map(x => x === "{context}" ? context : x));
  }
  return { name: agent.name, machine: machine ?? "", argv, ...(folder.trim() ? {folder: folder.trim()} : {}) };
}
