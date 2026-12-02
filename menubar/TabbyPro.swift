// A menu bar app that runs the Tabby Pro feed and can open at login. With the bar screen plugged in it runs `node lcd.cjs`, which
// feeds the screen and the phone page; with no screen it runs `node lcd.cjs --no-screen`, the phone page alone.
// Build it with ./build.sh. It has no window and no Dock icon, only the menu bar item.
import Cocoa
import CoreImage
import IOKit
import ServiceManagement

/// How the feed runs: with the bar screen (and the phone page), or the phone page alone.
enum Mode { case screen, phone }

/// Is the screen (the Trofeo Vision, USB 0416:5408) plugged in? Asked of IOKit, so it needs neither the driver nor the feed.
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
  let phoneStateItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let toggleItem = NSMenuItem(title: "", action: #selector(toggle), keyEquivalent: "")
  let restartItem = NSMenuItem(title: "Restart", action: #selector(restart), keyEquivalent: "")
  let pairItem = NSMenuItem(title: "Pair a phone…", action: #selector(pairPhone), keyEquivalent: "")
  let phoneItem = NSMenuItem(title: "Phone page (keeps running with no screen)", action: #selector(togglePhone), keyEquivalent: "")
  let autoStartItem = NSMenuItem(title: "Start when this app opens", action: #selector(toggleAutoStart), keyEquivalent: "")
  let loginItem = NSMenuItem(title: "Open at login", action: #selector(toggleLogin), keyEquivalent: "")
  let cpuItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let memItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let netItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
  let quitStopItem = NSMenuItem(title: "Quit and stop Tabby Pro", action: #selector(quitAndStop), keyEquivalent: "q")
  let quitKeepItem = NSMenuItem(title: "Quit, keep Tabby Pro running", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "")
  var missingChecks = 0 // refreshes in a row with no screen plugged in
  var wanted = false // the feed should run (false after Stop in the menu); the mode follows the screen
  var phones = 0 // phones with the phone page open, from the feed's GET /phones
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
    for entry in [toggleItem, restartItem, pairItem, phoneItem, autoStartItem, loginItem, quitStopItem] { entry.target = self }
    menu.addItem(cpuItem)
    menu.addItem(memItem)
    menu.addItem(netItem)
    menu.addItem(.separator())
    menu.addItem(stateItem)
    menu.addItem(phoneStateItem)
    menu.addItem(.separator())
    menu.addItem(toggleItem)
    menu.addItem(restartItem)
    menu.addItem(pairItem)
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
    menu.addItem(phoneItem)
    menu.addItem(autoStartItem)
    menu.addItem(loginItem)
    menu.addItem(.separator())
    // Two ways out. Quit and stop ends the feed and the driver too. Keeping it running is shown only while it runs.
    menu.addItem(quitStopItem)
    menu.addItem(quitKeepItem)
    item.menu = menu

    if defaults.object(forKey: "autoStart") == nil { defaults.set(true, forKey: "autoStart") }
    if defaults.object(forKey: "phone") == nil { defaults.set(true, forKey: "phone") }
    // refresh() starts the feed in the mode that fits: with the screen if it is plugged in, else the phone page alone.
    wanted = defaults.bool(forKey: "autoStart") || runningMode() != nil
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

  /// Which feed runs, if any. `npm run phone` counts as the phone mode too.
  func runningMode() -> Mode? {
    if shell("/usr/bin/pgrep", ["-f", "(^|/)node lcd\\.cjs --no-screen$"]) == 0 { return .phone }
    if shell("/usr/bin/pgrep", ["-f", "(^|/)node lcd\\.cjs$"]) == 0 { return .screen }
    return nil
  }

  func isRunning() -> Bool { runningMode() != nil }

  /// The mode that fits now: the screen when it is plugged in, else the phone page alone (when it is on), else nothing.
  /// The screen counts as gone after two checks in a row without it (about 6 seconds), so a loose cable does not flap.
  func fittingMode(plugged: Bool) -> Mode? {
    guard wanted else { return nil }
    if plugged || missingChecks < 2 { return plugged ? .screen : runningMode() ?? .screen }
    return defaults.bool(forKey: "phone") ? .phone : nil
  }

  func refresh() {
    let plugged = screenPlugged()
    missingChecks = plugged ? 0 : missingChecks + 1
    var mode = runningMode()
    let fits = fittingMode(plugged: plugged)
    // Switch when the screen comes or goes: with no screen nothing is drawn, sent or retried, and the driver is stopped; the
    // phone page carries on. After Stop in the menu nothing starts again by itself.
    if mode != fits && !(fits == .screen && !plugged) {
      if mode != nil { stop() }
      if let fits { start(fits) }
      mode = fits
    }
    let phoneOn = defaults.bool(forKey: "phone")
    stateItem.title = !plugged ? "No screen plugged in" : mode == .screen ? "Screen is running" : "Screen is stopped"
    phoneStateItem.title = !phoneOn ? "Phone page is off" : mode == nil ? "Phone page is stopped"
      : phones == 0 ? "Phone page is on · no phone open" : "Phone page is on · \(phones) phone\(phones == 1 ? "" : "s") open"
    toggleItem.title = mode != nil ? "Stop Tabby Pro" : "Start Tabby Pro"
    toggleItem.isEnabled = mode != nil || plugged || phoneOn
    restartItem.isEnabled = mode != nil
    pairItem.isEnabled = phoneOn
    quitKeepItem.isHidden = mode == nil
    phoneItem.state = phoneOn ? .on : .off
    autoStartItem.state = defaults.bool(forKey: "autoStart") ? .on : .off
    loginItem.state = SMAppService.mainApp.status == .enabled ? .on : .off
    countPhones()
  }

  /// Ask the feed how many phones have the page open, off the main thread; shown on the next refresh.
  func countPhones() {
    guard let url = URL(string: "http://127.0.0.1:47323/phones") else { return }
    URLSession.shared.dataTask(with: URLRequest(url: url, timeoutInterval: 1)) { [weak self] data, _, _ in
      let n = (data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] })?["phones"] as? Int ?? 0
      DispatchQueue.main.async { self?.phones = n }
    }.resume()
  }

  func menuNeedsUpdate(_ menu: NSMenu) { refresh(); refreshShowChecks() }

  /// macOS asks this before it shows each item of ours, and its answer wins over isEnabled.
  @objc func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
    if menuItem === toggleItem || menuItem === restartItem || menuItem === pairItem { return menuItem.isEnabled }
    return true
  }

  // MARK: actions

  func start(_ mode: Mode) {
    guard !dir.isEmpty, !isRunning() else { return }
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/bin/zsh")
    // The node found when the app was built: a menu bar app does not get the PATH a terminal has.
    let node = Bundle.main.object(forInfoDictionaryKey: "TabbyProNode") as? String ?? "node"
    let phone = defaults.bool(forKey: "phone") ? "" : "PHONE=0 "
    let args = mode == .phone ? "lcd.cjs --no-screen" : "lcd.cjs"
    p.arguments = ["-c", "cd '\(dir)' && \(phone)exec '\(node)' \(args) >> '\(log)' 2>&1"]
    try? p.run()
  }

  func stop() {
    _ = shell("/usr/bin/pkill", ["-f", "(^|/)node lcd\\.cjs( --no-screen)?$"])
    // The feed blanks the screen as it quits. Wait for it to finish (up to 5 seconds) before the rest is cleared.
    for _ in 0..<25 where isRunning() { Thread.sleep(forTimeInterval: 0.2) }
    // Killed outright: told to quit while it retries a hung screen, trcc can crash in libusb (see restartDriver in lcd.cjs).
    _ = shell("/usr/bin/pkill", ["-9", "-f", "trcc api"])
    _ = shell("/usr/bin/pkill", ["-9", "-f", "trcc daemon"])
  }

  @objc func toggle() {
    wanted = !isRunning()
    if !wanted { stop() }
    refresh()
  }

  /// Stop the feed and the driver, then quit: nothing of Tabby Pro is left running.
  @objc func quitAndStop() {
    wanted = false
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
    wanted = true
    refresh()
  }

  /// The phone page on or off. Off, the feed stops with the screen as it used to; a running feed restarts to take the change.
  @objc func togglePhone() {
    defaults.set(!defaults.bool(forKey: "phone"), forKey: "phone")
    if isRunning() { stop() }
    refresh()
  }

  /// Show the phone page's address as a QR code, to open it on the phone's camera: then Share > Add to Home Screen.
  @objc func pairPhone() {
    let keyFile = NSString(string: "~/.config/tabby-pro/phone-key").expandingTildeInPath
    let alert = NSAlert()
    guard let key = (try? String(contentsOfFile: keyFile, encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines), !key.isEmpty else {
      alert.messageText = "No pairing key yet"
      alert.informativeText = "Start Tabby Pro once with the phone page on: it makes the key."
      alert.runModal()
      return
    }
    // The Mac's .local name: the phone finds it on the same network, and it stays the same when the address changes.
    var host = ProcessInfo.processInfo.hostName
    if !host.hasSuffix(".local") { host = (host.split(separator: ".").first.map(String.init) ?? host) + ".local" }
    let address = "http://\(host):47324/?k=\(key)"
    alert.messageText = "Pair a phone"
    alert.informativeText = "On the phone, on the same network: point the camera at the code and open the page in Safari, then Share > Add to Home Screen. The address carries the pairing key, so show it only to your own phone."
    if let image = qrCode(address) {
      let view = NSImageView(frame: NSRect(x: 0, y: 0, width: 220, height: 220))
      view.image = image
      alert.accessoryView = view
    }
    alert.addButton(withTitle: "Done")
    alert.addButton(withTitle: "Copy the address")
    NSApp.activate(ignoringOtherApps: true)
    if alert.runModal() == .alertSecondButtonReturn {
      NSPasteboard.general.clearContents()
      NSPasteboard.general.setString(address, forType: .string)
    }
  }

  func qrCode(_ text: String) -> NSImage? {
    guard let filter = CIFilter(name: "CIQRCodeGenerator") else { return nil }
    filter.setValue(Data(text.utf8), forKey: "inputMessage")
    filter.setValue("M", forKey: "inputCorrectionLevel")
    guard let code = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)) else { return nil }
    let rep = NSCIImageRep(ciImage: code)
    let image = NSImage(size: NSSize(width: 220, height: 220))
    image.addRepresentation(rep)
    return image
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
