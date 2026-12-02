#!/usr/bin/env node
// Builds workmap/vendor/ from the lot-map plugin installed in Claude Code: its drawing code as plain JavaScript, for the work map
// server and the board. The folder is made, not kept in git: the server builds it when it starts, and again when lot-map changes.
//
// lot-map (https://github.com/alexeyw/lot-map, MIT, by Aleksei Volodin) is a Claude Code mod. Only its pure modules are taken:
// the stations and options, the colours, the naming of tool calls, the map drawing and the feed helpers. They import nothing from
// Claude Code. Types are stripped by Node itself (node:module stripTypeScriptTypes, Node 23.2 or later).
//
//   node workmap/vendor.mjs [lot-map folder]
//
// The lot-map folder is, in order: the argument, LOT_MAP_DIR, or where Claude Code installed the plugin
// (~/.claude/plugins/installed_plugins.json). Install it with: claude plugin install lot-map --marketplace alexeyw/lot-map

import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const MODULES = ['map', 'setup', 'palette', 'classify', 'draw', 'feed', 'text']
export const OUT = join(dirname(fileURLToPath(import.meta.url)), 'vendor')
const STAMP = join(OUT, 'from.json')

/** Where lot-map's files are, or null. */
export function findLotMap(given = process.env.LOT_MAP_DIR) {
  if (given) return existsSync(join(given, 'hooks', 'map.ts')) ? given : null
  try {
    const installed = JSON.parse(readFileSync(join(homedir(), '.claude', 'plugins', 'installed_plugins.json'), 'utf8'))
    for (const entry of installed.plugins?.['lot-map@lot-map'] ?? []) {
      if (entry.installPath && existsSync(join(entry.installPath, 'hooks', 'map.ts'))) return entry.installPath
    }
  } catch {
    // No plugins file.
  }
  return null
}

function versionOf(dir) {
  try {
    return JSON.parse(readFileSync(join(dir, '.claude-plugin', 'plugin.json'), 'utf8')).version ?? '?'
  } catch {
    return '?'
  }
}

/** Build workmap/vendor/ from lot-map in `dir`, unless it was already built from that same folder and version. */
export function build(dir, { force = false } = {}) {
  const from = { dir, version: versionOf(dir) }
  if (!force) {
    try {
      const was = JSON.parse(readFileSync(STAMP, 'utf8'))
      if (was.dir === from.dir && was.version === from.version && existsSync(join(OUT, 'map.js'))) return { ...from, built: false }
    } catch {
      // Not built yet.
    }
  }
  rmSync(OUT, { recursive: true, force: true })
  mkdirSync(OUT, { recursive: true })
  for (const name of MODULES) {
    const source = readFileSync(join(dir, 'hooks', `${name}.ts`), 'utf8')
    let js = stripTypeScriptTypes(source, { mode: 'strip' })
    // The browser and Node both need the file extension: './text' becomes './text.js'.
    js = js.replace(/(from\s+['"])(\.\/[\w-]+)(['"])/g, '$1$2.js$3')
    writeFileSync(join(OUT, `${name}.js`), `// lot-map ${from.version}, hooks/${name}.ts with its types stripped by workmap/vendor.mjs. MIT, Copyright (c) 2026 Aleksei Volodin.\n${js}`)
  }
  writeFileSync(join(OUT, 'package.json'), '{ "type": "module" }\n')
  if (existsSync(join(dir, 'LICENSE'))) writeFileSync(join(OUT, 'LICENSE'), readFileSync(join(dir, 'LICENSE')))
  writeFileSync(STAMP, JSON.stringify(from) + '\n')
  return { ...from, built: true }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const dir = findLotMap(process.argv[2])
  if (!dir) {
    console.error('lot-map was not found. Install it: claude plugin install lot-map --marketplace alexeyw/lot-map (or give its folder).')
    process.exit(1)
  }
  const made = build(dir, { force: true })
  console.log(`lot-map ${made.version} from ${dir} -> ${OUT}`)
}
