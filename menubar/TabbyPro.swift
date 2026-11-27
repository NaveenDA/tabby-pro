// A menu bar app that starts and stops the bar screen feed (node lcd.cjs) and can open at login.
// Build it with ./build.sh. It has no window and no Dock icon, only the menu bar item.
import Cocoa
import ServiceManagement

enum TabbyPro {
  /// The five RunCat365 cat frames (Apache 2.0, see NOTICE), as template images so the menu bar tints them for light and dark.
  static let frames: [NSImage] = (0..<5).compactMap { index in
    guard let url = Bundle.main.url(forResource: "cat_\(index)", withExtension: "png"), let image = NSImage(contentsOf: url) else { return nil }
    return solid(image)
  }

  /// The cat is drawn with soft, see-through edges (under half of its visible pixels are fully solid), which look faint at menu bar size.
  /// Every visible pixel is made about three times more solid, so the cat reads at full strength. The pixels are black, so only opacity changes.
  static func solid(_ image: NSImage) -> NSImage {
    let size = NSSize(width: 22, height: 22)
    image.size = size
    guard let source = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { image.isTemplate = true; return image }
    let width = source.width, height = source.height
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    guard let context = CGContext(data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { image.isTemplate = true; return image }
    context.draw(source, in: CGRect(x: 0, y: 0, width: width, height: height))
    for i in stride(from: 3, to: pixels.count, by: 4) { pixels[i] = UInt8(min(255, Int(pixels[i]) * 3)) }
    guard let bolder = context.makeImage() else { image.isTemplate = true; return image }
    let result = NSImage(cgImage: bolder, size: size)
    result.isTemplate = true
    return result
  }
}

/// CPU and memory of this Mac, read straight from the kernel (no commands, no cost).
enum Stats {
  private static var last: (busy: UInt64, total: UInt64)?

  /// CPU use in percent since the last call.
  static func cpu() -> Double {
    var info = host_cpu_load_info()
    var count = mach_msg_type_number_t(MemoryLayout<host_cpu_load_info>.stride / MemoryLayout<integer_t>.stride)
    let ok = withUnsafeMutablePointer(to: &info) {
      $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { host_statistics(mach_host_self(), HOST_CPU_LOAD_INFO, $0, &count) }
    }
    guard ok == KERN_SUCCESS else { return 0 }
    let t = info.cpu_ticks
    let busy = UInt64(t.0) + UInt64(t.1) + UInt64(t.3)
    let total = busy + UInt64(t.2)
    defer { last = (busy, total) }
    guard let last, total > last.total else { return 0 }
    return min(100, Double(busy - last.busy) / Double(total - last.total) * 100)
  }

  /// The system's own memory pressure: 1 normal, 2 warning, 4 critical.
  static func memoryPressure() -> Int {
    var level: Int32 = 1
    var size = MemoryLayout<Int32>.size
    sysctlbyname("kern.memorystatus_vm_pressure_level", &level, &size, nil, 0)
    return Int(level)
  }

  /// Memory a program could use right now (free, cached and purgeable pages), the total, and the share in use.
  static func memory() -> (availableGB: Double, totalGB: Double, usedPercent: Double) {
    var stats = vm_statistics64()
    var count = mach_msg_type_number_t(MemoryLayout<vm_statistics64>.stride / MemoryLayout<integer_t>.stride)
    let ok = withUnsafeMutablePointer(to: &stats) {
      $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { host_statistics64(mach_host_self(), HOST_VM_INFO64, $0, &count) }
    }
    let total = Double(ProcessInfo.processInfo.physicalMemory)
    guard ok == KERN_SUCCESS else { return (0, total / 1e9, 0) }
    let pages = UInt64(stats.free_count) + UInt64(stats.inactive_count) + UInt64(stats.purgeable_count)
    let available = min(total, Double(pages) * Double(getpagesize()))
    return (available / 1e9, total / 1e9, (1 - available / total) * 100)
  }
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
  let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
  let dir = Bundle.main.object(forInfoDictionaryKey: "TabbyProDir") as? String ?? ""
  let log = NSString(string: "~/Library/Logs/tabby-pro.log").expandingTildeInPath
  let defaults = UserDefaults.standard

  let stateItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let toggleItem = NSMenuItem(title: "", action: #selector(toggle), keyEquivalent: "")
  let restartItem = NSMenuItem(title: "Restart screen", action: #selector(restart), keyEquivalent: "")
  let autoStartItem = NSMenuItem(title: "Start the screen when this app opens", action: #selector(toggleAutoStart), keyEquivalent: "")
  let loginItem = NSMenuItem(title: "Open at login", action: #selector(toggleLogin), keyEquivalent: "")
  let cpuItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let memItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let netItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  var latency: Double? = 0
  var netTimer: Timer?
  var timer: Timer?
  var sampler: Timer?
  var frame = 0
  var cpuNow = 0.0

  func applicationDidFinishLaunching(_ notification: Notification) {
    NSApp.setActivationPolicy(.accessory)
    if let button = item.button {
      button.image = TabbyPro.frames.last
      button.toolTip = "Tabby Pro"
    }
    let menu = NSMenu()
    menu.delegate = self
    for entry in [toggleItem, restartItem, autoStartItem, loginItem] { entry.target = self }
    menu.addItem(cpuItem)
    menu.addItem(memItem)
    menu.addItem(netItem)
    menu.addItem(.separator())
    menu.addItem(stateItem)
    menu.addItem(.separator())
    menu.addItem(toggleItem)
    menu.addItem(restartItem)
    let refreshItem = NSMenuItem(title: "Refresh data now", action: #selector(refreshData), keyEquivalent: "r")
    refreshItem.target = self
    menu.addItem(refreshItem)
    menu.addItem(.separator())
    let logItem = NSMenuItem(title: "Open the log", action: #selector(openLog), keyEquivalent: "")
    logItem.target = self
    menu.addItem(logItem)
    let showParent = NSMenuItem(title: "Show on the screen", action: nil, keyEquivalent: "")
    showParent.submenu = buildShowMenu()
    menu.addItem(showParent)
    menu.addItem(autoStartItem)
    menu.addItem(loginItem)
    menu.addItem(.separator())
    let quit = NSMenuItem(title: "Quit (leaves the screen as it is)", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    menu.addItem(quit)
    item.menu = menu

    if defaults.object(forKey: "autoStart") == nil { defaults.set(true, forKey: "autoStart") }
    if defaults.bool(forKey: "autoStart") && !isRunning() { start() }
    refresh()
    timer = Timer.scheduledTimer(withTimeInterval: 3, repeats: true) { [weak self] _ in self?.refresh() }
    sample()
    sampler = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in self?.sample() }
    probeInternet()
    netTimer = Timer.scheduledTimer(withTimeInterval: 5, repeats: true) { [weak self] _ in self?.probeInternet() }
    runStep()
  }

  // MARK: the running cat and the numbers

  /// The cat runs faster the busier the CPU is, and the change is exaggerated so it shows: a frame every 0.18 s when quiet, 0.08 s at a load of 20,
  /// and the fastest 0.03 s from a load of 30 up.
  func runStep() {
    if !TabbyPro.frames.isEmpty {
      frame = (frame + 1) % TabbyPro.frames.count
      item.button?.image = TabbyPro.frames[frame]
    }
    let delay = max(0.03, 0.18 - cpuNow * 0.005)
    DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in self?.runStep() }
  }

  /// Every second: read the machine, and set how hard the cat runs. The cat is a "is it the machine?" gauge:
  /// it runs as fast as the busiest of the CPU and the memory pressure says, so a short spike shows at once and fades as it passes.
  /// A small dot beside it is the "is it the internet?" gauge: green, amber (slow) or red (no answer).
  func sample() {
    let cpu = Stats.cpu()
    let pressure = Stats.memoryPressure() // 1 normal, 2 warning, 4 critical
    let mem = Stats.memory()
    // Memory pressure counts as load, so a Mac that is swapping looks as strained as one with a busy CPU.
    let memoryLoad = pressure >= 4 ? 100.0 : pressure >= 2 ? 80.0 : 0.0
    cpuNow = max(cpu, memoryLoad)
    cpuItem.title = String(format: "Machine load  %.0f%%  (CPU %.0f%%)", cpuNow, cpu)
    memItem.title = "Memory  \(pressure >= 4 ? "critical" : pressure >= 2 ? "under pressure" : "fine") · \(String(format: "%.0f", mem.usedPercent))% in use"
    refreshNetworkDot()
  }

  /// Latency to a public server every 5 seconds, off the main thread. Slow is above 150 ms, down is no answer in a second.
  func probeInternet() {
    DispatchQueue.global(qos: .utility).async { [weak self] in
      let p = Process()
      p.executableURL = URL(fileURLWithPath: "/sbin/ping")
      p.arguments = ["-c", "1", "-W", "1000", "1.1.1.1"]
      let pipe = Pipe()
      p.standardOutput = pipe
      p.standardError = FileHandle.nullDevice
      var ms: Double?
      if (try? p.run()) != nil {
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        if let text = String(data: data, encoding: .utf8), let range = text.range(of: "time=") {
          ms = Double(text[range.upperBound...].prefix { $0.isNumber || $0 == "." })
        }
      }
      DispatchQueue.main.async { self?.latency = ms; self?.refreshNetworkDot() }
    }
  }

  func refreshNetworkDot() {
    let colour: NSColor
    let words: String
    if let ms = latency {
      colour = ms > 150 ? .systemOrange : .systemGreen
      words = ms > 150 ? "slow" : "fine"
      netItem.title = String(format: "Internet  %@ · %.0f ms", words, ms)
    } else {
      colour = .systemRed
      netItem.title = "Internet  no answer"
    }
    // The dot only shows when the internet is slow or down; a healthy connection leaves the cat alone.
    if let ms = latency, ms <= 150 {
      item.button?.title = ""
      item.button?.imagePosition = .imageOnly
    } else {
      item.button?.attributedTitle = NSAttributedString(string: " ●", attributes: [.font: NSFont.systemFont(ofSize: 9), .foregroundColor: colour])
      item.button?.imagePosition = .imageLeft
    }
  }

  // MARK: what the screen shows

  let showFile = NSString(string: "~/.config/tabby-pro/show.json").expandingTildeInPath
  /// (group, key, title). The group is "views", "tiles" or "top"; the page reads the same names.
  let showEntries: [(String, String, String)] = [
    ("heading", "", "Show on the screen"),
    ("only", "all", "Everything, taking turns"), ("only", "board", "Only the work map"), ("only", "flip", "Only the flip clock"),
    ("only", "dial", "Only the CPU and memory overview"), ("only", "calendar", "Only the calendar"),
    ("only", "review", "Only the review queue"), ("only", "sprint", "Only the sprint"),
    ("heading", "", "Views that fade in (when taking turns)"),
    ("views", "dial", "CPU and memory overview"), ("views", "flip", "Flip clock"), ("views", "calendar", "Calendar"),
    ("views", "review", "Review queue"), ("views", "sprint", "Sprint"),
    ("heading", "", "Tiles beside the dial"),
    ("tiles", "clock", "Clock"), ("tiles", "weather", "Weather"), ("tiles", "meeting", "Next meeting"),
    ("tiles", "review", "Pull requests to review"), ("tiles", "sprint", "Sprint"),
    ("heading", "", "Other"),
    ("top", "pet", "The running cat"), ("top", "meetingAlert", "Meeting alert"),
    ("top", "names", "Session titles and file names"),
  ]
  var showBoxes: [NSButton] = []

  func loadShow() -> [String: Any] {
    guard let data = FileManager.default.contents(atPath: showFile), let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [:] }
    return json
  }

  func isShown(_ group: String, _ key: String, in state: [String: Any]) -> Bool {
    if group == "only" { return (state["only"] as? String ?? "all") == key }
    if group == "top" { return state[key] as? Bool ?? true }
    return (state[group] as? [String: Any])?[key] as? Bool ?? true
  }

  func buildShowMenu() -> NSMenu {
    let menu = NSMenu()
    for (group, key, title) in showEntries {
      if group == "heading" {
        if !menu.items.isEmpty { menu.addItem(.separator()) }
        let heading = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        heading.isEnabled = false
        menu.addItem(heading)
      } else {
        // A tick box inside the menu item (a custom view), because clicking an ordinary menu item closes the menu.
        // This way you can tick several and watch the screen change.
        let box = NSButton(checkboxWithTitle: title, target: self, action: #selector(toggleShow(_:)))
        box.identifier = NSUserInterfaceItemIdentifier("\(group).\(key)")
        box.frame = NSRect(x: 16, y: 2, width: 250, height: 20)
        let holder = NSView(frame: NSRect(x: 0, y: 0, width: 280, height: 24))
        holder.addSubview(box)
        let entry = NSMenuItem()
        entry.view = holder
        menu.addItem(entry)
        showBoxes.append(box)
      }
    }
    return menu
  }

  func refreshShowChecks() {
    let state = loadShow()
    for box in showBoxes {
      let parts = (box.identifier?.rawValue ?? "").split(separator: ".").map(String.init)
      if parts.count == 2 { box.state = isShown(parts[0], parts[1], in: state) ? .on : .off }
    }
  }

  @objc func toggleShow(_ sender: NSButton) {
    let parts = (sender.identifier?.rawValue ?? "").split(separator: ".").map(String.init)
    guard parts.count == 2 else { return }
    var state = loadShow()
    let now = isShown(parts[0], parts[1], in: state)
    if parts[0] == "only" {
      // Like a radio button: choosing one replaces the others, and choosing "Everything" clears it.
      if parts[1] == "all" { state.removeValue(forKey: "only") } else { state["only"] = parts[1] }
    } else if parts[0] == "top" {
      state[parts[1]] = !now
    } else {
      var group = state[parts[0]] as? [String: Any] ?? [:]
      group[parts[1]] = !now
      state[parts[0]] = group
    }
    try? FileManager.default.createDirectory(atPath: (showFile as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
    if let data = try? JSONSerialization.data(withJSONObject: state, options: [.prettyPrinted, .sortedKeys]) {
      try? data.write(to: URL(fileURLWithPath: showFile), options: .atomic)
    }
    refreshShowChecks()
  }

  // MARK: state

  func shell(_ path: String, _ args: [String]) -> Int32 {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: path)
    p.arguments = args
    p.standardOutput = FileHandle.nullDevice
    p.standardError = FileHandle.nullDevice
    do { try p.run() } catch { return -1 }
    p.waitUntilExit()
    return p.terminationStatus
  }

  func isRunning() -> Bool { shell("/usr/bin/pgrep", ["-f", "(^|/)node lcd\\.cjs$"]) == 0 }

  func refresh() {
    let running = isRunning()
    stateItem.title = running ? "Screen is running" : "Screen is stopped"
    toggleItem.title = running ? "Stop screen" : "Start screen"
    restartItem.isEnabled = running
    autoStartItem.state = defaults.bool(forKey: "autoStart") ? .on : .off
    loginItem.state = SMAppService.mainApp.status == .enabled ? .on : .off
  }

  func menuNeedsUpdate(_ menu: NSMenu) { refresh(); refreshShowChecks() }

  // MARK: actions

  func start() {
    guard !dir.isEmpty, !isRunning() else { return }
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/bin/zsh")
    // The node found when the app was built: a menu bar app does not get the PATH a terminal has.
    let node = Bundle.main.object(forInfoDictionaryKey: "TabbyProNode") as? String ?? "node"
    p.arguments = ["-c", "cd '\(dir)' && exec '\(node)' lcd.cjs >> '\(log)' 2>&1"]
    try? p.run()
  }

  func stop() {
    _ = shell("/usr/bin/pkill", ["-f", "(^|/)node lcd\\.cjs$"])
    // The feed blanks the screen as it quits. Wait for it to finish (up to 5 seconds) before the rest is cleared.
    for _ in 0..<25 where isRunning() { Thread.sleep(forTimeInterval: 0.2) }
    _ = shell("/usr/bin/pkill", ["-f", "trcc api"])
  }

  @objc func toggle() { isRunning() ? stop() : start(); refresh() }

  /// Ask the feed to pull GitHub, Notion, the calendar and the weather right now (the same as `tabby-pro refresh`).
  @objc func refreshData() {
    guard let url = URL(string: "http://127.0.0.1:47323/refresh") else { return }
    var request = URLRequest(url: url, timeoutInterval: 60)
    request.httpMethod = "POST"
    URLSession.shared.dataTask(with: request).resume()
  }

  @objc func restart() {
    stop()
    Thread.sleep(forTimeInterval: 1.0)
    start()
    refresh()
  }

  @objc func openLog() { NSWorkspace.shared.open(URL(fileURLWithPath: log)) }

  @objc func toggleAutoStart() {
    defaults.set(!defaults.bool(forKey: "autoStart"), forKey: "autoStart")
    refresh()
  }

  @objc func toggleLogin() {
    do {
      if SMAppService.mainApp.status == .enabled { try SMAppService.mainApp.unregister() } else { try SMAppService.mainApp.register() }
    } catch {
      let alert = NSAlert()
      alert.messageText = "Could not change the login setting"
      alert.informativeText = error.localizedDescription
      alert.runModal()
    }
    refresh()
  }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.run()
