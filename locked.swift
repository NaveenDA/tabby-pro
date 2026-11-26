// Prints 1 when the Mac's screen is locked, otherwise 0.
import CoreGraphics
import Foundation

let session = CGSessionCopyCurrentDictionary() as? [String: Any]
print((session?["CGSSessionScreenIsLocked"] as? Bool ?? false) ? 1 : 0)
