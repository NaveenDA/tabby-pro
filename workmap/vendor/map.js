// lot-map 0.15.0 (66e4dc8), hooks/map.ts with its types stripped. MIT, Copyright (c) 2026 Aleksei Volodin.
// Made by workmap/vendor.mjs: change lot-map, not this file.
// What the map knows, by where it lives now. This file only hands it on, so that what read `./map` still does.
//   setup.ts     the stations and the person's options
//   palette.ts   the colors
//   classify.ts  which station an action belongs to and what to call it
//   draw.ts      the drawing
//   feed.ts      the rows under it
// Nothing here touches the engine.
export { STATIONS, setupFrom } from './setup.js'
                                    
export { COLOR_NAMES } from './palette.js'
export { classify, clean, firstLine, formatMs, formatTokens, memoryIds, shortModel } from './classify.js'
                                            
export { MAP_ASPECT, TRAIL_FADE_MS, TRAIL_HOLD_MS, drawMap, routeOf } from './draw.js'
export { LIST_ROWS, TASK_TOOLS, describeNow, foldRows, keepNewest, nowParts, stopOf, taskNotice, taskOf } from './feed.js'
                                 
