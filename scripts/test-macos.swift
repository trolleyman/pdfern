// Tests the app on macOS with real keys: opening a file as the Finder does, selecting, copying, highlighting, saving,
// quitting with and without changes, and getting changes back after a crash.
//
//     cargo build --release -p pdfrond-app
//     swift scripts/test-macos.swift <file.pdf> [folder for screenshots]
//
// Made for GitHub Actions. It types into whatever is in front and replaces what was copied, so elsewhere it wants PDFROND_TEST=1.
import AppKit

setvbuf(stdout, nil, _IONBF, 0)
let arguments = CommandLine.arguments
let environment = ProcessInfo.processInfo.environment
guard arguments.count > 1, environment["CI"] != nil || environment["PDFROND_TEST"] != nil else {
    print("usage: PDFROND_TEST=1 swift scripts/test-macos.swift <file.pdf> [folder for screenshots]")
    exit(2)
}
let files = FileManager.default
let shots = arguments.count > 2 ? arguments[2] : nil
let home = files.temporaryDirectory.appendingPathComponent("pdfrond-test-\(UUID().uuidString)")
let bundle = home.appendingPathComponent("PDFrond Test.app")
let paper = home.appendingPathComponent("My paper \u{e9}.pdf")
/// Where the app keeps its settings and copies.
let data = home.appendingPathComponent("data")
let name = "org.trolleyman.pdfrond.test"
var failed = 0

func run(_ program: String, _ arguments: String...) -> String {
    let process = Process(), pipe = Pipe()
    process.executableURL = URL(fileURLWithPath: program)
    process.arguments = arguments
    process.standardOutput = pipe
    do { try process.run() } catch { return "" }
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    return String(decoding: data, as: UTF8.self)
}

func wait(_ seconds: Double = 10, for test: () -> Bool) -> Bool {
    let end = Date().addingTimeInterval(seconds)
    while Date() < end {
        if test() { return true }
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
    }
    return false
}

func pause(_ seconds: Double) { _ = wait(seconds) { false } }

func check(_ what: String, _ good: Bool) {
    print(good ? "ok  " : "FAIL", what)
    if !good { failed += 1 }
    if let shots { _ = run("/usr/sbin/screencapture", "-x", "\(shots)/\(what.replacingOccurrences(of: " ", with: "-")).png") }
}

func app() -> NSRunningApplication? {
    NSRunningApplication.runningApplications(withBundleIdentifier: name).first { !$0.isTerminated }
}

func windows() -> Int {
    guard let app = app() else { return 0 }
    let windows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
    return windows.filter { $0[kCGWindowOwnerPID as String] as? pid_t == app.processIdentifier && $0[kCGWindowLayer as String] as? Int == 0 }.count
}

func hasWindow() -> Bool { windows() > 0 }

// By their place on a US keyboard.
let codes: [String: CGKeyCode] = ["a": 0, "s": 1, "h": 4, "z": 6, "c": 8, "q": 12, "w": 13, "]": 30, "return": 36, "escape": 53]
func key(_ key: String, _ flags: CGEventFlags = .maskCommand) {
    for down in [true, false] {
        let event = CGEvent(keyboardEventSource: nil, virtualKey: codes[key]!, keyDown: down)
        event?.flags = flags
        event?.post(tap: .cghidEventTap)
        pause(0.05)
    }
    pause(0.7)
}

func open(_ file: URL) {
    _ = run("/usr/bin/open", "-a", bundle.path, file.path)
}

func contents() -> Data { (try? Data(contentsOf: paper)) ?? Data() }

func setUp() throws {
    let program = bundle.appendingPathComponent("Contents/MacOS")
    try files.createDirectory(at: program, withIntermediateDirectories: true)
    try files.copyItem(atPath: environment["PDFROND_BINARY"] ?? "target/release/pdfrond", toPath: program.path + "/pdfrond")
    try files.copyItem(atPath: arguments[1], toPath: paper.path)
    let about: [String: Any] = [
        "CFBundleIdentifier": name, "CFBundleName": "PDFrond Test", "CFBundleExecutable": "pdfrond", "CFBundlePackageType": "APPL",
        "NSHighResolutionCapable": true, "LSEnvironment": ["PDFROND_DATA": data.path],
    ]
    let list = try PropertyListSerialization.data(fromPropertyList: about, format: .xml, options: 0)
    try list.write(to: bundle.appendingPathComponent("Contents/Info.plist"))
    _ = run("/usr/bin/codesign", "-f", "-s", "-", bundle.path)
    if let shots { try files.createDirectory(atPath: shots, withIntermediateDirectories: true) }
}

do { try setUp() } catch {
    print("could not set up: \(error)")
    exit(1)
}
let original = contents()

open(paper)
check("opens a file as the Finder does", wait(30, for: hasWindow))
pause(3)
app()?.activate(options: .activateIgnoringOtherApps)
pause(1)

NSPasteboard.general.clearContents()
key("a")
key("c")
let copied = wait { NSPasteboard.general.string(forType: .string)?.contains("Trace-based Just-in-Time") == true }
check("copies all text", copied)

key("h", [.maskCommand, .maskControl])
pause(2)
key("s")
let saved = wait { contents().count > original.count && contents().range(of: Data("/Highlight".utf8)) != nil }
check("highlights and saves", saved)
check("only adds to the file", contents().starts(with: original))

// Quitting as the Dock does, right after a change.
key("escape", [])
key("]")
app()?.terminate()
pause(2)
check("asks before quitting with changes", hasWindow())
key("escape", [])
key("z")
app()?.terminate()
check("quits without changes", wait { app() == nil })

open(paper)
_ = wait(30, for: hasWindow)
pause(2)
app()?.activate(options: .activateIgnoringOtherApps)
pause(1)
let second = home.appendingPathComponent("Another paper.pdf")
try? files.copyItem(at: paper, to: second)
open(second)
pause(3)
check("opens a second file in a tab", windows() == 1)
key("w")
check("closing a tab keeps the window", hasWindow())
key("q")
check("Cmd Q quits", wait { app() == nil })

// A crash, as the app gets no chance to do anything.
let copies = data.appendingPathComponent("recovery")
func hasCopy() -> Bool {
    let all = files.enumerator(atPath: copies.path)?.allObjects as? [String] ?? []
    return all.contains { $0.hasSuffix(".pdf") }
}
let before = contents()
open(paper)
_ = wait(30, for: hasWindow)
pause(2)
app()?.activate(options: .activateIgnoringOtherApps)
pause(1)
// Its folder is there from the start, so this also says whether it is the right one.
check("keeps no copy without changes", files.fileExists(atPath: copies.path) && !hasCopy())
key("]")
check("keeps a copy of changes", wait(20) { hasCopy() })
app()?.forceTerminate()
_ = wait { app() == nil }
pause(1)
check("a crash leaves the file alone", contents() == before && hasCopy())
_ = run("/usr/bin/open", "-a", bundle.path)
_ = wait(30, for: hasWindow)
pause(2)
app()?.activate(options: .activateIgnoringOtherApps)
pause(1)
check("offers the changes after a crash", hasWindow())
key("return", [])
pause(3)
key("s")
check("saves the changes after a crash", wait { contents() != before && contents().range(of: Data("/Rotate 90".utf8)) != nil })
pause(1)
check("keeps no copy after saving", !hasCopy())
app()?.terminate()
check("quits after that", wait { app() == nil })

app()?.forceTerminate()
try? files.removeItem(at: home)
print(failed == 0 ? "all passed" : "\(failed) failed")
exit(failed == 0 ? 0 : 1)
