// A pretend notes app for tests on a Mac. Writes what was done to ~/plan6-notes.jsonl. Built by desktop/driver/test/own.py
import AppKit
let log = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("plan6-notes.jsonl")
func event(_ what: String, _ more: [String: Any] = [:]) {
    var e = more; e["do"] = what; var d = try! JSONSerialization.data(withJSONObject: e); d.append(10)
    if let h = try? FileHandle(forWritingTo: log) { h.seekToEndOfFile(); h.write(d); h.closeFile() } else { try! d.write(to: log) }
}
final class Notes: NSObject, NSApplicationDelegate, NSTableViewDataSource, NSTableViewDelegate {
    let rows = ["Shopping", "Trip to Bandung", "Meeting"] + (1...40).map { "Old note \($0)" }
    let title = NSTextField(), text = NSTextView(), secret = NSSecureTextField(), table = NSTableView(); var window: NSWindow!
    func button(_ t: String, _ a: Selector, _ x: Int) -> NSButton { let b = NSButton(title: t, target: self, action: a); b.frame = NSRect(x: x, y: 12, width: 90, height: 28); return b }
    func applicationDidFinishLaunching(_: Notification) {
        window = NSWindow(contentRect: NSRect(x: 160, y: 200, width: 640, height: 420), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false); window.title = "Practice notes"; let v = window.contentView!
        title.frame = NSRect(x: 230, y: 380, width: 390, height: 24); title.setAccessibilityLabel("Title"); v.addSubview(title)
        let s = NSScrollView(frame: NSRect(x: 230, y: 90, width: 390, height: 280)); s.hasVerticalScroller = true; text.frame = NSRect(x: 0, y: 0, width: 390, height: 280); text.setAccessibilityLabel("Text"); text.isAutomaticQuoteSubstitutionEnabled = false; s.documentView = text; v.addSubview(s)
        secret.frame = NSRect(x: 230, y: 55, width: 200, height: 24); secret.setAccessibilityLabel("Secret"); secret.stringValue = "hidden"; v.addSubview(secret)
        let c = NSTableColumn(identifier: .init("n")); c.title = "Notes"; c.width = 180; table.addTableColumn(c); table.dataSource = self; table.delegate = self; table.target = self; table.doubleAction = #selector(open); let l = NSScrollView(frame: NSRect(x: 10, y: 55, width: 210, height: 350)); l.hasVerticalScroller = true; l.documentView = table; v.addSubview(l)
        let m = NSMenu(); m.addItem(withTitle: "Duplicate", action: #selector(copyIt), keyEquivalent: "").target = self; table.menu = m
        v.addSubview(button("Save", #selector(save), 230)); v.addSubview(button("Delete", #selector(del), 330)); let p = NSButton(checkboxWithTitle: "Pinned", target: self, action: #selector(pin)); p.frame = NSRect(x: 440, y: 16, width: 90, height: 20); v.addSubview(p)
        let bar = NSMenu(); for (n, items) in [("Practice", [("Quit", #selector(NSApplication.terminate(_:)), "q")]), ("File", [("Save note", #selector(save), "s"), ("Delete note", #selector(del), "")])] { let i = NSMenuItem(title: n, action: nil, keyEquivalent: ""); let sub = NSMenu(title: n); for (t, a, k) in items { let e = sub.addItem(withTitle: t, action: a, keyEquivalent: k); if n == "File" { e.target = self } }; i.submenu = sub; bar.addItem(i) }
        NSApp.mainMenu = bar; window.makeKeyAndOrderFront(nil); NSApp.activate(ignoringOtherApps: true); event("start")
    }
    func numberOfRows(in _: NSTableView) -> Int { rows.count }
    func tableView(_ t: NSTableView, viewFor _: NSTableColumn?, row: Int) -> NSView? { NSTextField(labelWithString: rows[row]) }
    @objc func save() { event("save", ["title": title.stringValue, "body": text.string]) }
    @objc func del() { event("delete") }
    @objc func pin(_ b: NSButton) { event("pin", ["on": b.state == .on]) }
    @objc func open() { if table.clickedRow >= 0 { event("open", ["title": rows[table.clickedRow]]); title.stringValue = rows[table.clickedRow] } }
    @objc func copyIt() { event("duplicate", ["title": table.clickedRow >= 0 ? rows[table.clickedRow] : ""]) }
}
let app = NSApplication.shared; let notes = Notes(); app.delegate = notes; app.setActivationPolicy(.regular); app.run()
