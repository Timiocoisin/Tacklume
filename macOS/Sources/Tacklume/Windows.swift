import AppKit
import TacklumeCore

final class Pin: NSPanel {
  var onClosed: (() -> Void)?
  override var canBecomeKey: Bool { true }
  init(image: CGImage) {
    let screen =
      NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) ?? NSScreen.main
    let visible = screen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1280, height: 800)
    let scale = screen?.backingScaleFactor ?? 1
    var size = CGSize(width: CGFloat(image.width) / scale, height: CGFloat(image.height) / scale)
    let factor = min(1, min(visible.width * 0.85 / size.width, visible.height * 0.85 / size.height))
    size.width *= factor
    size.height *= factor
    super.init(
      contentRect: CGRect(
        x: visible.midX - size.width / 2, y: visible.midY - size.height / 2, width: size.width,
        height: size.height),
      styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    isReleasedWhenClosed = false
    level = .floating
    hasShadow = true
    collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
    isMovableByWindowBackground = true
    let view = PinView(frame: CGRect(origin: .zero, size: size))
    view.image = NSImage(cgImage: image, size: size)
    view.imageScaling = .scaleProportionallyUpOrDown
    contentView = view
  }
  override func close() {
    super.close()
    onClosed?()
  }
}
private final class PinView: NSImageView {
  override var mouseDownCanMoveWindow: Bool { true }
  override var acceptsFirstResponder: Bool { true }
  override func mouseDown(with event: NSEvent) { window?.performDrag(with: event) }
  override func rightMouseDown(with event: NSEvent) { window?.close() }
  override func keyDown(with event: NSEvent) {
    if event.keyCode == 53 { window?.close() } else { super.keyDown(with: event) }
  }
}

final class TextResult: NSWindowController, NSWindowDelegate {
  private let textView = NSTextView()
  var onClosed: (() -> Void)?
  init(text: String) {
    let window = NSWindow(
      contentRect: CGRect(x: 0, y: 0, width: 620, height: 440),
      styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
    window.title = "识别文字"
    window.isReleasedWhenClosed = false
    super.init(window: window)
    window.delegate = self
    let scroll = NSScrollView()
    scroll.hasVerticalScroller = true
    scroll.borderType = .noBorder
    textView.string = text
    textView.isRichText = false
    textView.isEditable = true
    textView.font = .systemFont(ofSize: 16)
    textView.textContainerInset = CGSize(width: 16, height: 16)
    textView.isVerticallyResizable = true
    textView.isHorizontallyResizable = false
    textView.autoresizingMask = [.width]
    textView.textContainer?.widthTracksTextView = true
    textView.frame = CGRect(x: 0, y: 0, width: 620, height: 380)
    scroll.documentView = textView
    let copy = NSButton(title: "复制全部", target: self, action: #selector(copyText))
    copy.bezelStyle = .rounded
    copy.keyEquivalent = "\r"
    let close = NSButton(title: "关闭", target: self, action: #selector(closeResult))
    close.bezelStyle = .rounded
    let actions = NSStackView(views: [NSView(), close, copy])
    actions.spacing = 8
    let stack = NSStackView(views: [scroll, actions])
    stack.orientation = .vertical
    stack.edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 12, right: 12)
    stack.spacing = 8
    window.contentView = stack
    scroll.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
    actions.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -24).isActive = true
    window.center()
  }
  required init?(coder: NSCoder) { fatalError() }
  @objc private func copyText() {
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setString(textView.string, forType: .string)
  }
  @objc private func closeResult() { window?.close() }
  func windowWillClose(_ notification: Notification) { onClosed?() }
}
