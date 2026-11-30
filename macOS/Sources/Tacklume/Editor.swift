import AppKit
import TacklumeCore
import UniformTypeIdentifiers

@MainActor
final class Editor: NSObject {
  private var windows: [KeyWindow] = []
  private var canvases: [Canvas] = []
  private var snapshots: [Snapshot] = []
  private var active: Canvas?
  private var toolbar: NSPanel?
  private var buttons: [Tool: NSButton] = [:]
  private var undoButton: NSButton?, redoButton: NSButton?, scrollButton: NSButton?
  private let status = NSTextField(labelWithString: "")
  private var finished = false
  private var working = false
  private var ocrTask: Task<Void, Never>?
  var onFinish: (() -> Void)?
  var onPin: ((CGImage) -> Void)?
  var onScroll: ((Snapshot, CGRect) -> Void)?
  var onOCR: ((String) -> Void)?

  func present(_ snapshots: [Snapshot], initialTool: Tool = .select) {
    self.snapshots = snapshots
    for snapshot in snapshots {
      let window = makeWindow(frame: snapshot.screen.frame, overlay: true)
      let canvas = Canvas(
        frame: CGRect(origin: .zero, size: snapshot.screen.frame.size),
        document: CaptureDocument(image: snapshot.image))
      canvas.tool = initialTool
      canvas.windows = snapshot.windowBounds
      configure(canvas, window: window)
      // Vision runs off the main thread and never delays the capture interaction.
      let image = snapshot.image
      Task { [weak canvas] in
        let rectangles = await Task.detached { Recognition.rectangles(in: image) }.value
        canvas?.rectangles = rectangles
      }
    }
    focusWindow()
  }
  func presentImage(_ image: CGImage) {
    let screen = NSScreen.main?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1200, height: 800)
    let size = CGSize(width: min(1000, screen.width - 80), height: min(700, screen.height - 80))
    let frame = CGRect(
      x: screen.midX - size.width / 2, y: screen.midY - size.height / 2, width: size.width,
      height: size.height)
    let window = makeWindow(frame: frame, overlay: false)
    let scroll = NSScrollView(frame: CGRect(origin: .zero, size: size))
    scroll.hasVerticalScroller = true
    scroll.hasHorizontalScroller = true
    let scale = NSScreen.main?.backingScaleFactor ?? 1
    let canvas = Canvas(
      frame: CGRect(
        x: 0, y: 0, width: CGFloat(image.width) / scale, height: CGFloat(image.height) / scale),
      document: CaptureDocument(image: image, selectAll: true))
    canvas.usesBoundaryDetection = false
    configure(canvas, window: window)
    scroll.documentView = canvas
    window.contentView = scroll
    activate(canvas)
    focusWindow()
  }
  private func makeWindow(frame: CGRect, overlay: Bool) -> KeyWindow {
    let style: NSWindow.StyleMask = overlay ? .borderless : [.titled, .closable, .resizable]
    let window = KeyWindow(contentRect: frame, styleMask: style, backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.acceptsMouseMovedEvents = true
    window.title = "Tacklume"
    if overlay { window.setFrame(frame, display: false) }
    window.level = overlay ? .init(rawValue: NSWindow.Level.screenSaver.rawValue + 1) : .floating
    window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
    window.delegate = self
    windows.append(window)
    return window
  }
  private func configure(_ canvas: Canvas, window: KeyWindow) {
    canvas.onChange = { [weak self, weak canvas] in if let canvas { self?.activate(canvas) } }
    canvas.onAction = { [weak self, weak canvas] action in
      guard let self, let canvas else { return }
      self.active = canvas
      self.action(action)
    }
    window.contentView = canvas
    canvases.append(canvas)
    window.orderFrontRegardless()
  }
  private func focusWindow() {
    NSApp.activate(ignoringOtherApps: true)
    let window = windows.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) ?? windows.first
    window?.makeKeyAndOrderFront(nil)
    if let canvas = canvases.first(where: { $0.window === window }) {
      window?.makeFirstResponder(canvas)
    }
  }
  func finish() {
    guard !finished else { return }
    finished = true
    ocrTask?.cancel()
    NSColorPanel.shared.orderOut(nil)
    toolbar?.close()
    toolbar = nil
    for window in windows {
      window.delegate = nil
      window.close()
    }
    windows = []
    canvases = []
    onFinish?()
  }
  private func activate(_ canvas: Canvas) {
    guard !finished else { return }
    guard !canvas.document.selection.isEmpty else {
      toolbar?.orderOut(nil)
      return
    }
    if active !== canvas {
      active?.commitText()
      active = canvas
      for other in canvases where other !== canvas {
        other.document.selection = .zero
        other.needsDisplay = true
      }
    }
    if toolbar == nil { makeToolbar() }
    placeToolbar()
    updateButtons()
  }
  private func makeToolbar() {
    let stack = NSStackView()
    stack.orientation = .horizontal
    stack.spacing = 3
    stack.edgeInsets = NSEdgeInsets(top: 6, left: 7, bottom: 6, right: 7)
    for tool in Tool.allCases {
      let button = button(tool.symbol, tool.title, #selector(toolClicked(_:)))
      button.identifier = NSUserInterfaceItemIdentifier(tool.rawValue)
      button.setButtonType(.toggle)
      buttons[tool] = button
      stack.addArrangedSubview(button)
    }
    let color = NSColorWell(frame: CGRect(x: 0, y: 0, width: 30, height: 28))
    color.color = .systemRed
    color.target = self
    color.action = #selector(colorChanged(_:))
    color.toolTip = "颜色"
    color.widthAnchor.constraint(equalToConstant: 30).isActive = true
    stack.addArrangedSubview(color)
    let widths = NSPopUpButton()
    widths.addItems(withTitles: ["细", "中", "粗"])
    widths.selectItem(at: 1)
    widths.target = self
    widths.action = #selector(widthChanged(_:))
    widths.toolTip = "线宽"
    stack.addArrangedSubview(widths)
    undoButton = button("arrow.uturn.backward", "撤销 ⌘Z", #selector(undo))
    redoButton = button("arrow.uturn.forward", "重做 ⇧⌘Z", #selector(redo))
    stack.addArrangedSubview(undoButton!)
    stack.addArrangedSubview(redoButton!)
    for (symbol, title, action) in [
      ("pin", "贴图 P", "pin"), ("text.viewfinder", "文字识别 O", "ocr"),
      ("rectangle.expand.vertical", "滚动长截图", "scroll"), ("doc.on.doc", "复制 ⌘C / Enter", "copy"),
      ("square.and.arrow.down", "保存 PNG ⌘S", "save"), ("xmark", "取消 Esc", "cancel"),
      ("checkmark", "完成并复制", "copy"),
    ] {
      let b = button(symbol, title, #selector(actionClicked(_:)))
      b.identifier = NSUserInterfaceItemIdentifier(action)
      if action == "scroll" { scrollButton = b }
      stack.addArrangedSubview(b)
    }
    let container = NSStackView(views: [stack, status])
    container.orientation = .vertical
    container.spacing = 0
    status.font = .systemFont(ofSize: 11)
    status.textColor = .secondaryLabelColor
    status.stringValue = ""
    status.isHidden = true
    let scroll = NSScrollView()
    scroll.hasHorizontalScroller = true
    scroll.autohidesScrollers = true
    container.setFrameSize(container.fittingSize)
    scroll.documentView = container
    let panel = NSPanel(
      contentRect: CGRect(x: 0, y: 0, width: min(900, container.fittingSize.width), height: 56),
      styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    panel.isReleasedWhenClosed = false
    panel.level = .init(rawValue: NSWindow.Level.screenSaver.rawValue + 2)
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
    panel.hasShadow = true
    panel.contentView = scroll
    toolbar = panel
    // NSColorPanel is normally behind capture overlays; raise it with the toolbar.
    NSColorPanel.shared.level = .init(rawValue: NSWindow.Level.screenSaver.rawValue + 3)
  }
  private func button(_ symbol: String, _ title: String, _ selector: Selector) -> NSButton {
    let image =
      NSImage(systemSymbolName: symbol, accessibilityDescription: title) ?? NSImage(
        systemSymbolName: "questionmark", accessibilityDescription: title)!
    let b = NSButton(image: image, target: self, action: selector)
    b.toolTip = title
    b.setAccessibilityLabel(title)
    b.bezelStyle = .texturedRounded
    b.widthAnchor.constraint(equalToConstant: 28).isActive = true
    b.heightAnchor.constraint(equalToConstant: 28).isActive = true
    return b
  }
  private func placeToolbar() {
    guard let active, let window = active.window, let toolbar else { return }
    let screen = window.screen?.visibleFrame ?? window.frame
    let selection = active.document.selection.applying(
      CGAffineTransform(scaleX: 1 / active.scale, y: 1 / active.scale))
    let viewRect = active.convert(selection, to: nil)
    let rect = window.convertToScreen(viewRect)
    let width = min(toolbar.frame.width, screen.width - 16)
    let height = toolbar.frame.height
    let x = min(max(rect.maxX - width, screen.minX + 8), screen.maxX - width - 8)
    let y =
      rect.minY - height - 8 >= screen.minY
      ? rect.minY - height - 8 : min(screen.maxY - height - 8, rect.maxY + 8)
    toolbar.setFrame(
      CGRect(x: x, y: max(screen.minY + 8, y), width: width, height: height), display: true)
    toolbar.orderFrontRegardless()
  }
  private func updateButtons() {
    canvases.forEach { $0.isBusy = working }
    for (tool, b) in buttons {
      b.state = active?.tool == tool ? .on : .off
      b.isEnabled = !working
    }
    undoButton?.isEnabled = !working && (active?.document.canUndo ?? false)
    redoButton?.isEnabled = !working && (active?.document.canRedo ?? false)
    scrollButton?.isEnabled = !working && !snapshots.isEmpty
  }
  @objc private func toolClicked(_ sender: NSButton) {
    active?.commitText()
    guard let name = sender.identifier?.rawValue, let tool = Tool(rawValue: name) else { return }
    active?.tool = tool
    updateButtons()
  }
  @objc private func colorChanged(_ sender: NSColorWell) {
    active?.commitText()
    active?.ink = sender.color
  }
  @objc private func widthChanged(_ sender: NSPopUpButton) {
    active?.commitText()
    active?.width = [1, 3, 6][sender.indexOfSelectedItem]
  }
  @objc private func undo() {
    active?.commitText()
    active?.document.undo()
    active?.changed()
    updateButtons()
  }
  @objc private func redo() {
    active?.document.redo()
    active?.changed()
    updateButtons()
  }
  @objc private func actionClicked(_ sender: NSButton) {
    if let action = sender.identifier?.rawValue { self.action(action) }
  }
  private func exported() -> CGImage? {
    active?.commitText()
    return active?.document.export()
  }
  private func action(_ action: String) {
    if action == "cancel" {
      finish()
      return
    }
    guard !working else { return }
    if action.hasPrefix("colorCopied:") {
      if active?.document.selection.isEmpty == true {
        finish()
      } else {
        message("已复制 \(action.dropFirst(12))")
      }
      return
    }
    switch action {
    case "copy":
      guard let image = exported() else { return }
      if ImageOutput.copy(image) { finish() } else { message("复制失败，请重试") }
    case "pin":
      guard let image = exported() else { return }
      let callback = onPin
      finish()
      callback?(image)
    case "save": save()
    case "ocr": recognize()
    case "scroll":
      guard let active, let index = canvases.firstIndex(where: { $0 === active }),
        index < snapshots.count
      else { return }
      active.commitText()
      if !active.document.annotations.isEmpty {
        message("请先完成长截图，再添加标注")
        return
      }
      let snapshot = snapshots[index]
      let rect = active.document.crop
      let callback = onScroll
      finish()
      callback?(snapshot, rect)
    default: break
    }
  }
  private func message(_ text: String) {
    status.stringValue = text
    status.isHidden = false
    if let container = (toolbar?.contentView as? NSScrollView)?.documentView {
      container.setFrameSize(container.fittingSize)
    }
    toolbar?.setContentSize(CGSize(width: toolbar?.frame.width ?? 900, height: 74))
    placeToolbar()
  }
  private func save() {
    guard let image = exported() else { return }
    windows.forEach { $0.orderOut(nil) }
    toolbar?.orderOut(nil)
    NSColorPanel.shared.orderOut(nil)
    let panel = NSSavePanel()
    panel.allowedContentTypes = [.png]
    panel.nameFieldStringValue = "Tacklume-\(Int(Date().timeIntervalSince1970)).png"
    if panel.runModal() == .OK, let url = panel.url {
      do {
        try ImageOutput.png(image).write(to: url, options: .atomic)
        finish()
        return
      } catch { message("保存失败：\(error.localizedDescription)") }
    }
    windows.forEach { $0.orderFrontRegardless() }
    active?.window?.makeKeyAndOrderFront(nil)
    toolbar?.orderFrontRegardless()
  }
  private func recognize() {
    guard let image = exported() else { return }
    working = true
    updateButtons()
    message("正在识别文字…")
    ocrTask = Task { [weak self] in
      let result = await Task.detached { Result { try Recognition.text(in: image) } }.value
      guard let self, !Task.isCancelled, !self.finished else { return }
      self.working = false
      self.updateButtons()
      switch result {
      case .success(let text):
        if text.isEmpty {
          self.message("未识别到文字，请调整选区后重试")
        } else {
          let callback = self.onOCR
          self.finish()
          callback?(text)
        }
      case .failure(let error): self.message("识别失败：\(error.localizedDescription)")
      }
    }
  }
}
extension Editor: NSWindowDelegate {
  func windowShouldClose(_ sender: NSWindow) -> Bool {
    finish()
    return false
  }
}
