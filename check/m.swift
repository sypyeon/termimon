import Cocoa
func wins() -> [(String, CGRect)] {
  let l = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
  return l.filter { ($0["kCGWindowOwnerName"] as? String) == "termimon" }.map { w in
    let r = CGRect(dictionaryRepresentation: w["kCGWindowBounds"] as! CFDictionary)!
    return ("termimon", r) }
}
let a = CommandLine.arguments
// The menu is the widest one that is tall; the pet is the lowest.
func pick(_ n: String) -> CGRect { let w = wins().map { $0.1 }.sorted { $0.maxY > $1.maxY }; if w.isEmpty { print("no window"); exit(0) }; return n == "pet" ? w.first! : w.last! }
func post(_ t: CGEventType, _ p: CGPoint, _ b: CGMouseButton = .left) { CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: b)!.post(tap: .cghidEventTap); usleep(150000) }
if a[1] == "list" { print("trusted", AXIsProcessTrusted(), "screen", NSScreen.screens.map { ($0.frame, $0.visibleFrame) }); for w in wins() { print("  window", w.1) }; let f = NSWorkspace.shared.frontmostApplication; print("  front", f?.localizedName ?? "-"); exit(0) }
// Until another window appears, as the body is left or right of the middle.
if a[1] == "try" { for i in 0..<8 { let r = pick("pet"); let p = CGPoint(x: r.minX + r.width * (i % 2 == 0 ? 0.35 : 0.65), y: r.minY + r.height * 0.65); post(.mouseMoved, p)
  if a[2] == "left" { post(.leftMouseDown, p); post(.leftMouseUp, p) } else { post(.rightMouseDown, p, .right); post(.rightMouseUp, p, .right) }
  usleep(500000); if wins().count > 1 { print("  try", i); break } }; exit(0) }
let r = pick(a[2])
if a[1] == "drag" { let p = CGPoint(x: r.midX, y: r.minY + r.height * 0.6), q = CGPoint(x: Double(a[3])!, y: Double(a[4])!)
  post(.mouseMoved, p); post(.leftMouseDown, p); for i in 1...10 { let t = CGFloat(i) / 10; post(.leftMouseDragged, CGPoint(x: p.x + (q.x - p.x) * t, y: p.y + (q.y - p.y) * t)) }; print("  held at", pick("pet")); post(.leftMouseUp, q); exit(0) }
let p = CGPoint(x: r.minX + r.width * Double(a[3])!, y: r.minY + r.height * Double(a[4])!)
post(.mouseMoved, p)
if a[1] == "click" { post(.leftMouseDown, p); post(.leftMouseUp, p) }
if a[1] == "rclick" { post(.rightMouseDown, p, .right); post(.rightMouseUp, p, .right) }
