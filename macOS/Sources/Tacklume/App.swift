import AppKit
import Carbon
import TacklumeCore
import UniformTypeIdentifiers

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
  private let service = CaptureService()
  private var statusItem: NSStatusItem?
  private var hotKey: EventHotKeyRef?, handler: EventHandlerRef?
  private var editor: Editor?, scroll: ScrollCapture?
  private var pins: [Pin] = []
  private var results: [TextResult] = []
  private var capturing = false
  private var launcher: NSWindow?
  func applicationWillFinishLaunching(_ notification: Notification) {
    StartupLog.write("willFinishLaunching")
  }
  func applicationDidFinishLaunching(_ notification: Notification) {
    StartupLog.write("didFinishLaunching")
    if let id = Bundle.main.bundleIdentifier,
      NSRunningApplication.runningApplications(withBundleIdentifier: id).contains(where: {
        $0.processIdentifier != getpid()
      })
    {
      NSApp.terminate(nil)
      return
    }
    NSApp.setActivationPolicy(.regular)
    let menu = NSMenu()
    add(menu, "打开 Tacklume", #selector(showLauncher))
    add(menu, "开始截图", #selector(capture))
    add(menu, "屏幕取色", #selector(colorCapture))
    add(menu, "关闭全部贴图", #selector(closePins))
    menu.addItem(.separator())
    add(menu, "屏幕录制权限…", #selector(permissions))
    menu.addItem(.separator())
    add(menu, "退出 Tacklume", #selector(quit))
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    item.button?.image = NSImage(
      systemSymbolName: "viewfinder", accessibilityDescription: "Tacklume")
    item.button?.toolTip = "Tacklume · Ctrl+Shift+F12"
    item.menu = menu
    statusItem = item
    registerShortcut()
    showLauncher()
    // A real image can be opened for editing without screen-recording permission.
    if let i = CommandLine.arguments.firstIndex(of: "--open"),
      CommandLine.arguments.indices.contains(i + 1)
    {
      let path = CommandLine.arguments[i + 1]
      if let image = NSImage(contentsOfFile: path)?.cgImage(
        forProposedRect: nil, context: nil, hints: nil)
      {
        openEditor(image: image)
      } else {
        alert("无法打开图片：\(path)")
      }
    } else if CommandLine.arguments.contains("--capture") {
      capture()
    }
  }
  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
    showLauncher()
    return true
  }
  @objc private func showLauncher() {
    if launcher == nil {
      let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 380, height: 230),
        styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
      window.title = "Tacklume"
      window.isReleasedWhenClosed = false
      let captureButton = NSButton(title: "开始截图", target: self, action: #selector(capture))
      captureButton.bezelStyle = .rounded
      captureButton.keyEquivalent = "\r"
      let colorButton = NSButton(title: "屏幕取色", target: self, action: #selector(colorCapture))
      colorButton.bezelStyle = .rounded
      let openButton = NSButton(title: "打开图片…", target: self, action: #selector(openImage))
      openButton.bezelStyle = .rounded
      let shortcut = NSTextField(labelWithString: "Ctrl + Shift + F12")
      shortcut.textColor = .secondaryLabelColor
      let stack = NSStackView(views: [captureButton, colorButton, openButton, shortcut])
      stack.orientation = .vertical
      stack.spacing = 12
      stack.translatesAutoresizingMaskIntoConstraints = false
      let content = NSView(frame: CGRect(x: 0, y: 0, width: 380, height: 230))
      content.addSubview(stack)
      NSLayoutConstraint.activate([
        stack.centerXAnchor.constraint(equalTo: content.centerXAnchor),
        stack.centerYAnchor.constraint(equalTo: content.centerYAnchor),
        captureButton.widthAnchor.constraint(equalToConstant: 200),
        colorButton.widthAnchor.constraint(equalTo: captureButton.widthAnchor),
        openButton.widthAnchor.constraint(equalTo: captureButton.widthAnchor)
      ])
      window.contentView = content
      window.center()
      launcher = window
    }
    NSApp.activate(ignoringOtherApps: true)
    launcher?.makeKeyAndOrderFront(nil)
    StartupLog.write("launcher visible=\(launcher?.isVisible ?? false)")
  }
  @objc private func openImage() {
    guard editor == nil, scroll == nil, !capturing else { return }
    let panel = NSOpenPanel()
    panel.allowedContentTypes = [.png, .jpeg, .tiff, .heic]
    panel.allowsMultipleSelection = false
    guard panel.runModal() == .OK, let url = panel.url,
      let image = NSImage(contentsOf: url)?.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return }
    launcher?.orderOut(nil)
    openEditor(image: image)
  }
  private func add(_ menu: NSMenu, _ title: String, _ action: Selector) {
    let item = menu.addItem(withTitle: title, action: action, keyEquivalent: "")
    item.target = self
  }
  private func registerShortcut() {
    var type = EventTypeSpec(
      eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
    let context = Unmanaged.passUnretained(self).toOpaque()
    let installed = InstallEventHandler(
      GetApplicationEventTarget(),
      { _, _, pointer in
        guard let pointer else { return OSStatus(eventNotHandledErr) }
        Task { @MainActor in
          Unmanaged<AppDelegate>.fromOpaque(pointer).takeUnretainedValue().capture()
        }
        return noErr
      }, 1, &type, context, &handler)
    let registered = RegisterEventHotKey(
      UInt32(kVK_F12), UInt32(controlKey | shiftKey), EventHotKeyID(signature: 0x5441_434B, id: 1),
      GetApplicationEventTarget(), 0, &hotKey)
    if installed != noErr || registered != noErr { alert("Ctrl+Shift+F12 注册失败，请从菜单栏截图。") }
  }
  @objc private func capture() { startCapture(tool: .select) }
  @objc private func colorCapture() { startCapture(tool: .color) }
  private func startCapture(tool: Tool) {
    guard !capturing, editor == nil, scroll == nil else { return }
    guard CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() else {
      alert("请在系统设置的「隐私与安全性 → 屏幕与系统音频录制」中允许 Tacklume，然后退出并重新打开应用。")
      return
    }
    launcher?.orderOut(nil)
    capturing = true
    Task { [weak self] in
      guard let self else { return }
      defer { self.capturing = false }
      do {
        let snapshots = try await self.service.snapshots()
        let editor = self.makeEditor()
        editor.present(snapshots, initialTool: tool)
      } catch { self.showLauncher(); self.alert("截图失败：\(error.localizedDescription)") }
    }
  }
  private func makeEditor() -> Editor {
    let next = Editor()
    next.onFinish = { [weak self] in self?.editor = nil }
    next.onPin = { [weak self] image in self?.pin(image) }
    next.onOCR = { [weak self] text in self?.showText(text) }
    next.onScroll = { [weak self] snapshot, rect in self?.startScroll(snapshot, rect) }
    editor = next
    return next
  }
  private func openEditor(image: CGImage) { makeEditor().presentImage(image) }
  private func pin(_ image: CGImage) {
    let pin = Pin(image: image)
    pin.onClosed = { [weak self, weak pin] in self?.pins.removeAll { $0 === pin } }
    pins.append(pin)
    pin.orderFrontRegardless()
  }
  private func showText(_ text: String) {
    let result = TextResult(text: text)
    result.onClosed = { [weak self, weak result] in self?.results.removeAll { $0 === result } }
    results.append(result)
    result.showWindow(nil)
    NSApp.activate(ignoringOtherApps: true)
    result.window?.makeKeyAndOrderFront(nil)
  }
  private func startScroll(_ snapshot: Snapshot, _ rect: CGRect) {
    do {
      let next = try ScrollCapture(service: service, snapshot: snapshot, rect: rect)
      next.onFinish = { [weak self] image in
        self?.scroll = nil
        if let image { self?.openEditor(image: image) }
      }
      scroll = next
      next.start()
    } catch { alert(error.localizedDescription) }
  }
  @objc private func closePins() {
    let closing = pins
    pins = []
    closing.forEach { $0.close() }
  }
  @objc private func permissions() {
    if let url = URL(
      string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
    {
      NSWorkspace.shared.open(url)
    }
  }
  @objc private func quit() { NSApp.terminate(nil) }
  func applicationWillTerminate(_ notification: Notification) {
    if let hotKey { UnregisterEventHotKey(hotKey) }
    if let handler { RemoveEventHandler(handler) }
    editor?.finish()
    scroll?.cancel()
    closePins()
  }
  private func alert(_ text: String) {
    NSApp.activate(ignoringOtherApps: true)
    let alert = NSAlert()
    alert.messageText = "Tacklume"
    alert.informativeText = text
    alert.runModal()
  }
}
@main struct Tacklume {
  @MainActor static func main() {
    StartupLog.write("main")
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    StartupLog.write("delegate installed")
    withExtendedLifetime(delegate) { app.run() }
  }
}
