// A menu bar app that starts and stops the bar screen (feed/target/release/tabby-native) and can open at login.
// Build it with ./build.sh. It has no window and no Dock icon, only the menu bar item.
import Cocoa
import IOKit
import ServiceManagement

/// Is the screen (the Trofeo Vision, USB 0416:5408) plugged in? Asked of IOKit, so it works whether the screen program runs or not.
func screenPlugged() -> Bool {
  guard let match = IOServiceMatching("IOUSBHostDevice") as NSMutableDictionary? else { return false }
  match["idVendor"] = 0x0416
  match["idProduct"] = 0x5408
  var found: io_iterator_t = 0
  guard IOServiceGetMatchingServices(kIOMainPortDefault, match as CFDictionary, &found) == KERN_SUCCESS else { return false }
  defer { IOObjectRelease(found) }
  let device = IOIteratorNext(found)
  guard device != 0 else { return false }
  IOObjectRelease(device)
  return true
}

enum TabbyPro {
  /// The menu bar icon: a wide bar screen with two cat ears and two eyes, the cat that watches your sessions. Drawn in code, so it is
  /// sharp at any scale, and a template image, so the menu bar tints it for light and dark.
  static let icon: NSImage = {
    let image = NSImage(size: NSSize(width: 26, height: 18), flipped: false) { _ in
      NSColor.black.setFill()
      NSColor.black.setStroke()
      // The screen: a wide rounded bar.
      let screen = NSBezierPath(roundedRect: NSRect(x: 1.5, y: 1.5, width: 23, height: 11), xRadius: 3.2, yRadius: 3.2)
      screen.lineWidth = 1.7
      screen.stroke()
      // The ears, sitting on the top edge.
      for ear in [[(3.4, 11.6), (3.4, 16.8), (8.6, 11.6)], [(22.6, 11.6), (22.6, 16.8), (17.4, 11.6)]] {
        let path = NSBezierPath()
        path.move(to: NSPoint(x: ear[0].0, y: ear[0].1))
        path.line(to: NSPoint(x: ear[1].0, y: ear[1].1))
        path.line(to: NSPoint(x: ear[2].0, y: ear[2].1))
        path.close()
        path.fill()
      }
      // The eyes.
      for x in [9.4, 16.6] {
        NSBezierPath(ovalIn: NSRect(x: x - 1.8, y: 5.2, width: 3.6, height: 3.6)).fill()
      }
      return true
    }
    image.isTemplate = true
    return image
  }()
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
  // Ticked: this Mac and the VMs in config.local.json ("vms") send status lines and work map events. Unticked: "tabby-pro
  // off" on each, so nothing is sent and no work map runs (working from home, no screen).
  let workMapItem = NSMenuItem(title: "Work map on this Mac and the VMs", action: #selector(toggleWorkMap), keyEquivalent: "")
  let cpuItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let memItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let netItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let quitStopItem = NSMenuItem(title: "Quit and stop the screen", action: #selector(quitAndStop), keyEquivalent: "q")
  let quitKeepItem = NSMenuItem(title: "Quit, keep the screen showing", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "")
  var missingChecks = 0 // refreshes in a row with no screen plugged in
  var stoppedForNoScreen = false // the app stopped the feed because the screen went; it starts it again when the screen is back
  var latency: Double? = 0
  var netTimer: Timer?
  var timer: Timer?
  var sampler: Timer?
  var cpuNow = 0.0

  func applicationDidFinishLaunching(_ notification: Notification) {
    NSApp.setActivationPolicy(.accessory)
    if let button = item.button {
      button.image = TabbyPro.icon
      button.toolTip = "Tabby Pro"
    }
    let menu = NSMenu()
    menu.delegate = self
    for entry in [toggleItem, restartItem, autoStartItem, loginItem, workMapItem, quitStopItem] { entry.target = self }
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
    menu.addItem(workMapItem)
    menu.addItem(autoStartItem)
    menu.addItem(loginItem)
    menu.addItem(.separator())
    // Two ways out. Quit and stop ends the screen program too. Keeping the screen showing only makes sense with a screen
    // plugged in and the feed running, so that one is hidden otherwise.
    menu.addItem(quitStopItem)
    menu.addItem(quitKeepItem)
    item.menu = menu

    if defaults.object(forKey: "autoStart") == nil { defaults.set(true, forKey: "autoStart") }
    // With no screen plugged in, wait for it: refresh() starts the feed when the screen appears.
    if defaults.bool(forKey: "autoStart") && !isRunning() {
      if screenPlugged() { start() } else { stoppedForNoScreen = true }
    }
    refresh()
    timer = Timer.scheduledTimer(withTimeInterval: 3, repeats: true) { [weak self] _ in self?.refresh() }
    sample()
    sampler = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in self?.sample() }
    probeInternet()
    netTimer = Timer.scheduledTimer(withTimeInterval: 5, repeats: true) { [weak self] _ in self?.probeInternet() }
  }

  // MARK: the numbers in the menu

  /// Every second: read the machine for the load line in the menu (the busier of the CPU and the memory pressure).
  /// A small dot beside the icon is the "is it the internet?" gauge: amber (slow) or red (no answer).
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
    // The dot only shows when the internet is slow or down; a healthy connection leaves the icon alone.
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
    ("only", "all", "Everything, taking turns"), ("only", "board", "Only the board"), ("only", "flip", "Only the flip clock"),
    ("only", "dial", "Only the CPU and memory overview"), ("only", "calendar", "Only the calendar"),
    ("only", "review", "Only the review queue"), ("only", "sprint", "Only the sprint"),
    ("only", "top3", "Only today's top 3"), ("only", "usage", "Only Claude Code today"), ("only", "uptime", "Only the status page"),
    ("heading", "", "Views that fade in (when taking turns)"),
    ("views", "dial", "CPU and memory overview"), ("views", "flip", "Flip clock"), ("views", "calendar", "Calendar"),
    ("views", "review", "Review queue"), ("views", "sprint", "Sprint"),
    ("views", "top3", "Today's top 3"), ("views", "usage", "Claude Code today"), ("views", "uptime", "Status page"),
    ("heading", "", "Tiles beside the dial"),
    ("tiles", "clock", "Clock"), ("tiles", "weather", "Weather"), ("tiles", "meeting", "Next meeting"),
    ("tiles", "review", "Pull requests to review"), ("tiles", "sprint", "Sprint"),
    ("heading", "", "Other"),
    ("top", "meetingAlert", "Meeting alert"),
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

  static let feedPattern = "(^|/)tabby-native$"
  func isRunning() -> Bool { shell("/usr/bin/pgrep", ["-f", AppDelegate.feedPattern]) == 0 }

  func refresh() {
    var running = isRunning()
    let plugged = screenPlugged()
    // No screen for two checks in a row (about 6 seconds): stop the feed, so nothing is drawn, sent or retried.
    // When the screen comes back, start again, but only if it was this that stopped them, never after a Stop from the menu.
    missingChecks = plugged ? 0 : missingChecks + 1
    if running && missingChecks >= 2 {
      stop()
      stoppedForNoScreen = true
      running = false
    } else if plugged && stoppedForNoScreen && !running {
      stoppedForNoScreen = false
      start()
      running = true
    }
    stateItem.title = !plugged ? "No screen plugged in" : running ? "Screen is running" : "Screen is stopped"
    toggleItem.title = running ? "Stop screen" : "Start screen"
    toggleItem.isEnabled = plugged || running
    restartItem.isEnabled = running && plugged
    quitKeepItem.isHidden = !(plugged && running)
    autoStartItem.state = defaults.bool(forKey: "autoStart") ? .on : .off
    workMapItem.state = workMapOn ? .on : .off
    loginItem.state = SMAppService.mainApp.status == .enabled ? .on : .off
  }

  func menuNeedsUpdate(_ menu: NSMenu) { refresh(); refreshShowChecks() }

  /// macOS asks this before it shows each item of ours, and its answer wins over isEnabled. With no screen there is nothing to
  /// start or restart.
  @objc func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
    if menuItem === toggleItem || menuItem === restartItem { return menuItem.isEnabled }
    return true
  }

  // MARK: actions

  func start() {
    guard !dir.isEmpty, !isRunning() else { return }
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/bin/zsh")
    // The node found when the app was built: a menu bar app does not get the PATH a terminal has.
    let node = Bundle.main.object(forInfoDictionaryKey: "TabbyProNode") as? String ?? "node"
    // NODE: the screen starts the work map server with it if nobody has. MAX_KBPS: gentle on the screen's firmware until a
    // long run on the real screen says more is safe.
    p.arguments = ["-c", "cd '\(dir)' && NODE='\(node)' MAX_KBPS=450 exec ./feed/target/release/tabby-native >> '\(log)' 2>&1"]
    try? p.run()
  }

  func stop() {
    _ = shell("/usr/bin/pkill", ["-f", AppDelegate.feedPattern])
    // The feed blanks the screen and tells the VMs to stop sending as it quits; a sleeping VM takes a few seconds to
    // time out. Wait for it to finish (up to 15 seconds), so a restart does not find the old one still running.
    for _ in 0..<75 where isRunning() { Thread.sleep(forTimeInterval: 0.2) }
  }

  @objc func toggle() {
    if isRunning() { stop(); stoppedForNoScreen = false } else { start() }
    refresh()
  }

  /// Stop the feed, then quit: nothing of Tabby Pro is left running.
  @objc func quitAndStop() {
    stop()
    NSApp.terminate(nil)
  }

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

  // MARK: the work map switch

  let offFile = NSString(string: "~/.config/tabby-pro/off").expandingTildeInPath
  var workMapOn: Bool { !FileManager.default.fileExists(atPath: offFile) }

  /// The VMs from config.local.json ("vms": ssh host names) and where tabby-pro lives on them ("vmDir").
  func vmConfig() -> (hosts: [String], dir: String) {
    let url = URL(fileURLWithPath: dir).appendingPathComponent("config.local.json")
    guard let data = try? Data(contentsOf: url),
          let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return ([], "~/work/tabby-pro") }
    return (json["vms"] as? [String] ?? [], json["vmDir"] as? String ?? "~/work/tabby-pro")
  }

  /// "tabby-pro off" (or on) here and on each VM, in the background so the menu never waits on a VM. A VM that does not
  /// answer is named in a message, with the command to run there later.
  @objc func toggleWorkMap() {
    guard !dir.isEmpty else { return }
    let verb = workMapOn ? "off" : "on"
    let (hosts, vmDir) = vmConfig()
    let local = "\(dir)/tabby-pro"
    DispatchQueue.global(qos: .userInitiated).async {
      _ = self.shell(local, [verb])
      var missed: [String] = []
      for host in hosts {
        let code = self.shell("/usr/bin/ssh", ["-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-o", "ClearAllForwardings=yes",
                                               host, "\(vmDir)/tabby-pro \(verb)"])
        if code != 0 { missed.append(host) }
      }
      DispatchQueue.main.async {
        self.refresh()
        guard !missed.isEmpty else { return }
        let alert = NSAlert()
        alert.messageText = "Work map \(verb) on this Mac, but not on \(missed.joined(separator: ", "))"
        alert.informativeText = "It did not answer (asleep?). Run this there later:\n\(vmDir)/tabby-pro \(verb)"
        alert.runModal()
      }
    }
  }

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
