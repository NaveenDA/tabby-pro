// Prints today's events from the Mac's Calendar as JSON, in the shape the calendar view reads.
//   swift calendar.swift --list                 lists the calendar names
//   swift calendar.swift "Work" "Pesto"         today's events from calendars with these names (none given: all)
import EventKit
import Foundation

let store = EKEventStore()
let semaphore = DispatchSemaphore(value: 0)
var granted = false
if #available(macOS 14.0, *) {
  store.requestFullAccessToEvents { ok, _ in granted = ok; semaphore.signal() }
} else {
  store.requestAccess(to: .event) { ok, _ in granted = ok; semaphore.signal() }
}
semaphore.wait()
guard granted else {
  FileHandle.standardError.write("Calendar access was not allowed.\n".data(using: .utf8)!)
  exit(2)
}

let args = Array(CommandLine.arguments.dropFirst())
if args.first == "--list" {
  for calendar in store.calendars(for: .event) { print("\(calendar.source.title) / \(calendar.title)") }
  exit(0)
}

let start = Calendar.current.startOfDay(for: Date())
let end = Calendar.current.date(byAdding: .day, value: 1, to: start)!
let wanted = args.isEmpty ? nil : store.calendars(for: .event).filter { args.contains($0.title) || args.contains($0.source.title + " / " + $0.title) }
let iso = ISO8601DateFormatter()
var events: [[String: Any]] = []
for event in store.events(matching: store.predicateForEvents(withStart: start, end: end, calendars: wanted)) {
  if event.status == .canceled { continue }
  // Skip meetings you declined.
  if let me = event.attendees?.first(where: { $0.isCurrentUser }), me.participantStatus == .declined { continue }
  let url = (event.url?.absoluteString ?? "") + (event.notes ?? "") + (event.location ?? "")
  events.append([
    "title": event.title ?? "Meeting",
    "start": iso.string(from: event.startDate),
    "end": iso.string(from: event.endDate),
    "allDay": event.isAllDay,
    "people": (event.attendees?.count ?? 0),
    "video": url.contains("meet.google.com") || url.contains("zoom.us") || url.contains("teams.microsoft.com"),
  ])
}
let out: [String: Any] = ["at": Int(Date().timeIntervalSince1970 * 1000), "events": events]
let data = try JSONSerialization.data(withJSONObject: out)
print(String(data: data, encoding: .utf8)!)
