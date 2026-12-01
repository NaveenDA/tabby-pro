#!/usr/bin/env node
// Copies lot-map's drawing code into workmap/vendor/ as plain JavaScript, for the work map server and the board.
// lot-map (https://github.com/alexeyw/lot-map, MIT, by Aleksei Volodin) is a Claude Code mod; only its pure modules are taken:
// the stations and options, the colours, the naming of tool calls, the map drawing and the feed helpers. They import nothing
// from Claude Code. Types are stripped by Node itself (node:module stripTypeScriptTypes, Node 23.2 or later).
//
//   node workmap/vendor.mjs [lot-map checkout] [git ref]
//
// Defaults: the lot-map marketplace clone Claude Code keeps (~/.claude/plugins/marketplaces/lot-map) at origin/HEAD.
// Run it again to take a newer lot-map, then look at the board before committing.

import { execFileSync } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const MODULES = ['map', 'setup', 'palette', 'classify', 'draw', 'feed', 'text']
const repo = process.argv[2] ?? join(homedir(), '.claude', 'plugins', 'marketplaces', 'lot-map')
const ref = process.argv[3] ?? 'origin/HEAD'
const out = join(dirname(fileURLToPath(import.meta.url)), 'vendor')
const git = (...args) => execFileSync('git', ['-C', repo, ...args], { encoding: 'utf8' })

const version = JSON.parse(git('show', `${ref}:.claude-plugin/plugin.json`)).version
const commit = git('rev-parse', '--short', ref).trim()
mkdirSync(out, { recursive: true })
for (const name of MODULES) {
  const source = git('show', `${ref}:hooks/${name}.ts`)
  let js = stripTypeScriptTypes(source, { mode: 'strip' })
  // The browser and Node both need the file extension: './text' becomes './text.js'.
  js = js.replace(/(from\s+['"])(\.\/[\w-]+)(['"])/g, '$1$2.js$3')
  const head = `// lot-map ${version} (${commit}), hooks/${name}.ts with its types stripped. MIT, Copyright (c) 2026 Aleksei Volodin.\n// Made by workmap/vendor.mjs: change lot-map, not this file.\n`
  writeFileSync(join(out, `${name}.js`), head + js)
}
writeFileSync(join(out, 'LICENSE'), git('show', `${ref}:LICENSE`))
console.log(`lot-map ${version} (${commit}) -> ${out}: ${MODULES.join(', ')}`)
