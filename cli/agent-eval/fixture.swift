// Native macOS window for the desktop tasks of `agent-doctor agent-eval`.
// Usage: <binary> <spec.json> <state.json>
// The spec describes pages of labels, fields, checkboxes and buttons.
// Every button press appends the page's values to the state file, which the
// checker reads. The app never touches anything else.

import AppKit
import Foundation

struct Control: Decodable {
    var kind: String
    var id: String?
    var label: String
    var value: String?
    var checked: Bool?
    var goto: String?
    var record: String?
    var done: String?
}

struct Page: Decodable {
    var id: String
    var controls: [Control]
}

struct Spec: Decodable {
    var title: String
    var start: String
    var pages: [Page]
}

final class Fixture: NSObject, NSApplicationDelegate {
    let spec: Spec
    let statePath: String
    let parent = getppid()
    var window: NSWindow!
    var page = ""
    var fields: [String: NSTextField] = [:]
    var checks: [String: NSButton] = [:]
    var states: [String: NSTextField] = [:]
    var actions: [Control] = []
    var status: NSTextField!
    var records: [[String: Any]] = []
    var visited: [String] = []

    init(spec: Spec, statePath: String) {
        self.spec = spec
        self.statePath = statePath
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        window = NSWindow(
            contentRect: NSRect(x: 160, y: 160, width: 520, height: 520),
            styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = spec.title
        window.isReleasedWhenClosed = false
        // Stay reachable when the person is on another desktop or in a full-screen app.
        window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        show(spec.start)
        window.orderFrontRegardless()
        save()
        Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { _ in
            if getppid() != self.parent { exit(0) }
        }
    }

    func save() {
        let body: [String: Any] = ["page": page, "visited": visited, "records": records]
        if let data = try? JSONSerialization.data(withJSONObject: body) {
            try? data.write(to: URL(fileURLWithPath: statePath), options: .atomic)
        }
    }

    func show(_ id: String) {
        guard let next = spec.pages.first(where: { $0.id == id }) else { return }
        page = id
        visited.append(id)
        fields = [:]
        checks = [:]
        states = [:]
        actions = []
        let view = NSView(frame: NSRect(x: 0, y: 0, width: 520, height: 520))
        var y: CGFloat = 470
        for control in next.controls {
            switch control.kind {
            case "text":
                let label = NSTextField(labelWithString: control.label)
                label.frame = NSRect(x: 24, y: y, width: 470, height: 22)
                view.addSubview(label)
            case "field":
                let label = NSTextField(labelWithString: control.label)
                label.frame = NSRect(x: 24, y: y, width: 150, height: 22)
                view.addSubview(label)
                let field = NSTextField(frame: NSRect(x: 180, y: y, width: 310, height: 24))
                field.stringValue = control.value ?? ""
                field.placeholderString = control.label
                field.setAccessibilityLabel(control.label)
                view.addSubview(field)
                fields[control.id ?? control.label] = field
            case "check":
                // The state is spelled out, so it can be read without a picture.
                let box = NSButton(checkboxWithTitle: control.label, target: self, action: #selector(toggled(_:)))
                box.frame = NSRect(x: 24, y: y, width: 240, height: 24)
                box.state = (control.checked ?? false) ? .on : .off
                view.addSubview(box)
                let state = NSTextField(labelWithString: "")
                state.frame = NSRect(x: 270, y: y, width: 230, height: 22)
                view.addSubview(state)
                let key = control.id ?? control.label
                checks[key] = box
                states[key] = state
                toggled(box)
            case "button":
                let button = NSButton(title: control.label, target: self, action: #selector(press(_:)))
                button.frame = NSRect(x: 24, y: y - 4, width: 260, height: 30)
                button.tag = actions.count
                actions.append(control)
                view.addSubview(button)
            default:
                continue
            }
            y -= 40
        }
        status = NSTextField(labelWithString: "")
        status.frame = NSRect(x: 24, y: max(y, 10), width: 470, height: 22)
        view.addSubview(status)
        window.contentView = view
        window.makeFirstResponder(nil)
        if window.isVisible { save() }
    }

    @objc func toggled(_ sender: NSButton) {
        for (key, box) in checks where box === sender {
            states[key]?.stringValue = "\(box.title)当前：\(box.state == .on ? "开启" : "关闭")"
        }
    }

    @objc func press(_ sender: NSButton) {
        let control = actions[sender.tag]
        if let name = control.record {
            var values: [String: String] = [:]
            for (key, field) in fields { values[key] = field.stringValue }
            for (key, box) in checks { values[key] = box.state == .on ? "true" : "false" }
            records.append(["action": name, "values": values])
            status.stringValue = control.done ?? "已保存"
            save()
        }
        if let goto = control.goto { show(goto) }
    }
}

let args = CommandLine.arguments
guard args.count >= 3,
    let data = FileManager.default.contents(atPath: args[1]),
    let spec = try? JSONDecoder().decode(Spec.self, from: data)
else {
    FileHandle.standardError.write("usage: fixture spec.json state.json\n".data(using: .utf8)!)
    exit(2)
}
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = Fixture(spec: spec, statePath: args[2])
app.delegate = delegate
app.run()
