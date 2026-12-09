#!/usr/bin/env node
/**
 * DMWipe installer.
 *
 * Finds a Vencord checkout, drops the plugin into src/userplugins/DMWipe,
 * then builds and injects. Safe to re-run: the old index.tsx is backed up.
 *
 * Flags: --path <dir>  skip detection and use this Vencord checkout
 *        --yes         no prompts
 */

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { copyFile, mkdir, readFile, writeFile } from "node:fs/promises";
import { homedir, platform } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline/promises";

const PLUGIN_NAME = "DMWipe";
const PLUGIN_FILE = "index.tsx";
const RAW_URL = "https://raw.githubusercontent.com/HyawiiGithub/dmWipe/main/index.tsx";
const LOCAL_SRC = join(dirname(process.execPath), PLUGIN_FILE);

const argv = process.argv.slice(2);
const flag = (name: string) => argv.includes(name);
const flagValue = (name: string) => {
    const i = argv.indexOf(name);
    return i >= 0 ? argv[i + 1] : undefined;
};

const ASSUME_YES = flag("--yes");

const rl = createInterface({ input: process.stdin, output: process.stdout });

const say = (s = "") => console.log(s);
const ok = (s: string) => console.log(`  [ok]   ${s}`);
const warn = (s: string) => console.log(`  [warn] ${s}`);
const bad = (s: string) => console.log(`  [fail] ${s}`);

async function pause(msg = "Press Enter to close...") {
    if (ASSUME_YES) return;
    await rl.question(`\n${msg}`);
}

async function run(cmd: string, args: string[], cwd: string) {
    return new Promise<number>(resolveRun => {
        const child = spawn(cmd, args, { cwd, stdio: "inherit", shell: platform() === "win32" });
        child.on("error", () => resolveRun(-1));
        child.on("close", code => resolveRun(code ?? -1));
    });
}

async function runQuiet(cmd: string, args: string[]) {
    return new Promise<{ code: number; out: string; }>(resolveRun => {
        const child = spawn(cmd, args, { shell: platform() === "win32" });
        let out = "";
        child.stdout?.on("data", d => (out += d));
        child.stderr?.on("data", d => (out += d));
        child.on("error", () => resolveRun({ code: -1, out }));
        child.on("close", code => resolveRun({ code: code ?? -1, out }));
    });
}

async function isVencord(dir: string) {
    try {
        const pkg = JSON.parse(await readFile(join(dir, "package.json"), "utf8"));
        if (typeof pkg?.name === "string" && pkg.name.toLowerCase().includes("vencord")) return true;
        if (pkg?.scripts?.build && existsSync(join(dir, "src", "Vencord.ts"))) return true;
    } catch { /* not a candidate */ }
    return existsSync(join(dir, "src", "Vencord.ts")) && existsSync(join(dir, "src", "userplugins"));
}

async function scan(root: string, depth: number, hits: Set<string>) {
    if (depth < 0 || !existsSync(root)) return;
    if (await isVencord(root)) hits.add(resolve(root));

    let entries: string[] = [];
    try {
        const { readdir } = await import("node:fs/promises");
        entries = (await readdir(root, { withFileTypes: true }))
            .filter(e => e.isDirectory() && !e.name.startsWith(".") && e.name !== "node_modules" && e.name !== "dist")
            .map(e => e.name);
    } catch { return; }

    for (const name of entries.slice(0, 60)) {
        await scan(join(root, name), depth - 1, hits);
    }
}

async function findVencord(): Promise<string[]> {
    const explicit = flagValue("--path");
    if (explicit) return (await isVencord(resolve(explicit))) ? [resolve(explicit)] : [];

    const home = homedir();
    const roots = [
        process.cwd(),
        home,
        join(home, "Desktop"),
        join(home, "Documents"),
        join(home, "Downloads"),
        join(home, "source"),
        join(home, "repos"),
        join(home, "dev"),
        join(home, "projects"),
        join(home, "code")
    ];

    if (platform() === "win32") {
        for (const env of ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "SystemDrive"]) {
            const v = process.env[env];
            if (v) roots.push(v, join(v, "Desktop"), join(v, "Documents"), join(v, "source"));
        }
        roots.push("C:\\", "C:\\dev", "C:\\source", "C:\\repos");
    }

    const hits = new Set<string>();
    for (const root of new Set(roots)) await scan(root, root.endsWith(":\\") ? 3 : 2, hits);
    return [...hits];
}

async function fetchPlugin(): Promise<string | null> {
    // Prefer the copy shipped next to the exe so the installer works offline.
    try {
        const local = await readFile(LOCAL_SRC, "utf8");
        if (local.includes("definePlugin") && local.includes(PLUGIN_NAME)) return local;
    } catch { /* not shipped */ }

    try {
        const res = await fetch(RAW_URL, { headers: { "cache-control": "no-cache" } });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const text = await res.text();
        if (!text.includes("definePlugin")) throw new Error("unexpected payload");
        return text;
    } catch (e: any) {
        bad(`Could not download the plugin: ${e?.message ?? e}`);
        return null;
    }
}

async function main() {
    say("");
    say("  DMWipe installer");
    say("  Bulk-delete DMs from Vencord.");
    say("  ------------------------------------------------");
    say("");

    if (platform() !== "win32") warn("Built for Windows. Continuing anyway.");
    if (process.env.ADMIN_CHECKED !== "1") say("  No admin rights needed. Close Discord before the last step.");
    say("");

    const node = await runQuiet("node", ["--version"]);
    if (node.code !== 0) {
        bad("Node.js is not installed. Get the LTS build from https://nodejs.org and re-run.");
        return 1;
    }
    const major = Number(node.out.replace(/^v/, "").split(".")[0]);
    if (!Number.isFinite(major) || major < 20) {
        bad(`Node.js ${node.out.trim()} is too old. Vencord needs 20 or newer.`);
        return 1;
    }
    ok(`Node.js ${node.out.trim()}`);

    const pnpm = await runQuiet("pnpm", ["--version"]);
    if (pnpm.code !== 0) {
        bad("pnpm is not installed. Run 'corepack enable pnpm' in an admin terminal, then re-run this installer.");
        return 1;
    }
    ok(`pnpm ${pnpm.out.trim()}`);

    say("");
    say("  Looking for a Vencord checkout...");
    const found = await findVencord();

    let target: string | undefined;

    if (found.length === 1) {
        target = found[0];
    } else if (found.length > 1) {
        say("");
        found.forEach((f, i) => say(`   ${i + 1}. ${f}`));
        say("");
        const answer = await rl.question(`  Which one? [1-${found.length}] `);
        target = found[Number(answer.trim()) - 1];
    } else {
        say("");
        warn("No Vencord source folder found.");
        say("");
        say("  Vencord has to be installed from source for userplugins to work:");
        say("    git clone https://github.com/Vendicated/Vencord");
        say("    cd Vencord");
        say("    pnpm install");
        say("    pnpm build");
        say("    pnpm inject");
        say("");
        say("  If you already have it somewhere, paste the folder path now.");
        say("  Leave blank to stop.");
        say("");
        const answer = (await rl.question("  Vencord folder: ")).trim().replace(/^"|"$/g, "");
        if (answer && await isVencord(resolve(answer))) target = resolve(answer);
    }

    if (!target) {
        bad("No usable Vencord checkout. Nothing was changed.");
        return 1;
    }

    ok(`Vencord: ${target}`);

    if (existsSync(join(target, "src", "plugins", "userplugins"))) {
        warn("Found src/plugins/userplugins. The scanner will miss it — move it to src/userplugins.");
    }

    const plugin = await fetchPlugin();
    if (!plugin) return 1;

    const destDir = join(target, "src", "userplugins", PLUGIN_NAME);
    const destFile = join(destDir, PLUGIN_FILE);

    await mkdir(destDir, { recursive: true });

    if (existsSync(destFile)) {
        const backup = `${destFile}.bak`;
        await copyFile(destFile, backup);
        warn(`Existing plugin backed up to ${backup}`);
    }

    await writeFile(destFile, plugin, "utf8");
    ok(`Installed ${PLUGIN_NAME} into src/userplugins`);

    if (!existsSync(join(target, "node_modules"))) {
        say("");
        say("  Installing dependencies (a few minutes)...");
        if (await run("pnpm", ["install"], target) !== 0) {
            bad("pnpm install failed.");
            return 1;
        }
    }

    say("");
    say("  Building...");
    if (await run("pnpm", ["build"], target) !== 0) {
        bad("Build failed. Scroll up for the compiler error.");
        return 1;
    }
    ok("Build finished");

    say("");
    if (!ASSUME_YES) {
        const go = (await rl.question("  Close Discord now, then press Enter to inject. [Enter] ")).trim();
        void go;
    }

    say("  Injecting...");
    if (await run("pnpm", ["inject"], target) !== 0) {
        bad("Inject failed. Close Discord completely and run 'pnpm inject' in the Vencord folder.");
        return 1;
    }

    say("");
    ok("Done.");
    say("");
    say("  Start Discord, then Settings -> Vencord -> Plugins -> enable DMWipe.");
    say("  Right-click any DM and pick 'Dry Run (preview)' first.");
    say("");
    return 0;
}

main()
    .then(async code => {
        await pause();
        rl.close();
        process.exit(code);
    })
    .catch(async e => {
        bad(e?.stack ?? String(e));
        await pause();
        rl.close();
        process.exit(1);
    });
