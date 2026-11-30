import AppKit
import TacklumeCore

final class KeyWindow: NSWindow {
  override var canBecomeKey: Bool { true }
  override var canBecomeMain: Bool { true }
}

final class Canvas: NSView {
  let document: CaptureDocument
  var tool: Tool = .select { didSet { needsDisplay = true } }
  var ink: NSColor = .systemRed
  var width: CGFloat = 3
  var onChange: (() -> Void)?
  var onAction: ((String) -> Void)?
  var windows: [CGRect] = []
  var rectangles: [CGRect] = []
  var usesBoundaryDetection = true
  var isBusy = false
  private var tracking: NSTrackingArea?
  private var hovered: CGRect?
  private var pointer: CGPoint = .zero
  private var drag: SelectionDrag?
  private var downPoint: CGPoint = .zero
  private var draft: Annotation?
  private var input: NSTextField?
  private var textOrigin: CGPoint = .zero
  private var textColor: NSColor = .red
  private var textWidth: CGFloat = 3
  private var sample: Raster?
  private var sampleRevision = -1
  private var revision = 0
  override var isFlipped: Bool { true }
  override var acceptsFirstResponder: Bool { true }
  var scale: CGFloat { CGFloat(document.image.width) / max(1, bounds.width) }
  init(frame: CGRect, document: CaptureDocument) {
    self.document = document
    super.init(frame: frame)
  }
  required init?(coder: NSCoder) { fatalError() }
  override func updateTrackingAreas() {
    if let tracking { removeTrackingArea(tracking) }
    tracking = NSTrackingArea(
      rect: .zero, options: [.mouseMoved, .activeAlways, .inVisibleRect], owner: self, userInfo: nil
    )
    addTrackingArea(tracking!)
    super.updateTrackingAreas()
  }
  override func resetCursorRects() {
    addCursorRect(bounds, cursor: tool == .select ? .crosshair : .crosshair)
  }
  private func point(_ event: NSEvent) -> CGPoint {
    let p = convert(event.locationInWindow, from: nil)
    return CGPoint(
      x: min(max(p.x * scale, 0), CGFloat(document.image.width) - 0.001),
      y: min(max(p.y * scale, 0), CGFloat(document.image.height) - 0.001))
  }
  override func mouseMoved(with event: NSEvent) {
    pointer = point(event)
    if document.selection.isEmpty && usesBoundaryDetection {
      hovered = BoundarySelection.candidate(
        at: pointer, windows: windows, rectangles: rectangles, bounds: document.bounds)
    }
    needsDisplay = true
  }
  override func draw(_ dirtyRect: NSRect) {
    guard let cg = NSGraphicsContext.current?.cgContext else { return }
    cg.saveGState()
    cg.scaleBy(x: 1 / scale, y: 1 / scale)
    Renderer.drawImage(document.image, in: document.bounds)
    cg.saveGState()
    cg.clip(to: document.selection)
    for item in document.annotations { Renderer.draw(item, original: document.image) }
    if let draft { Renderer.draw(draft, original: document.image) }
    cg.restoreGState()
    cg.restoreGState()
    let current = document.selection.isEmpty ? (hovered ?? .zero) : document.selection
    let r = current.applying(CGAffineTransform(scaleX: 1 / scale, y: 1 / scale))
    let shade = NSBezierPath(rect: bounds)
    if !r.isEmpty { shade.appendRect(r) }
    shade.windingRule = .evenOdd
    NSColor.black.withAlphaComponent(0.4).setFill()
    shade.fill()
    if !r.isEmpty {
      NSColor.systemBlue.setStroke()
      let path = NSBezierPath(rect: r)
      path.lineWidth = 1
      path.stroke()
      if tool == .select && !document.selection.isEmpty {
        NSColor.white.setFill()
        for p in SelectionDrag.handles(r) {
          CGRect(x: p.x - 3, y: p.y - 3, width: 6, height: 6).fill()
        }
      }
      let label = "\(Int(current.width)) × \(Int(current.height))"
      (label as NSString).draw(
        at: CGPoint(x: r.minX, y: max(4, r.minY - 24)),
        withAttributes: [
          .font: NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .medium),
          .foregroundColor: NSColor.white,
          .backgroundColor: NSColor.black.withAlphaComponent(0.7),
        ])
    }
    if tool == .color { drawLoupe() }
  }
  private func colorSample() -> Raster {
    if sampleRevision != revision || sample == nil {
      // Color picking includes visible annotations. The full image preserves coordinates.
      let old = document.selection
      document.selection = document.bounds
      sample = Raster(image: document.export() ?? document.image)
      document.selection = old
      sampleRevision = revision
    }
    return sample!
  }
  private func drawLoupe() {
    let raster = colorSample()
    guard let pixel = raster.pixel(x: Int(pointer.x), y: Int(pointer.y)) else { return }
    let x = min(max(8, pointer.x / scale + 20), max(8, bounds.width - 174))
    let y = min(max(8, pointer.y / scale + 20), max(8, bounds.height - 146))
    NSColor.windowBackgroundColor.setFill()
    NSBezierPath(roundedRect: CGRect(x: x, y: y, width: 166, height: 138), xRadius: 9, yRadius: 9)
      .fill()
    NSGraphicsContext.current?.imageInterpolation = .none
    // Each source pixel occupies one visible cell, including at image edges.
    for dy in -4...4 {
      for dx in -4...4 {
        let sx = min(max(Int(pointer.x) + dx, 0), raster.width - 1)
        let sy = min(max(Int(pointer.y) + dy, 0), raster.height - 1)
        raster.pixel(x: sx, y: sy)?.color.setFill()
        CGRect(x: x + 47 + CGFloat(dx) * 9, y: y + 43 + CGFloat(dy) * 9, width: 9, height: 9).fill()
      }
    }
    NSColor.white.setStroke()
    NSBezierPath(rect: CGRect(x: x + 47, y: y + 43, width: 9, height: 9)).stroke()
    ("\(pixel.hex)\n\(pixel.rgb)" as NSString).draw(
      at: CGPoint(x: x + 10, y: y + 94),
      withAttributes: [
        .font: NSFont.monospacedSystemFont(ofSize: 12, weight: .medium),
        .foregroundColor: NSColor.labelColor,
      ])
  }
  override func mouseDown(with event: NSEvent) {
    guard !isBusy else { return }
    commitText()
    window?.makeFirstResponder(self)
    let p = point(event)
    downPoint = p
    if tool == .color {
      if let pixel = colorSample().pixel(x: Int(p.x), y: Int(p.y)) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(pixel.hex, forType: .string)
        onAction?("colorCopied:\(pixel.hex)")
      }
      return
    }
    if tool == .select || document.selection.isEmpty {
      drag = SelectionDrag.begin(p, rect: document.selection, tolerance: 7 * scale)
      return
    }
    guard document.selection.contains(p) else { return }
    if tool == .text {
      textOrigin = p
      textColor = ink
      textWidth = width * scale
      let field = NSTextField(
        frame: CGRect(
          x: p.x / scale, y: p.y / scale,
          width: max(40, (document.selection.maxX - p.x) / scale), height: max(30, width * 6 + 8)))
      field.font = .systemFont(ofSize: max(16 / scale, width * 6))
      field.textColor = ink
      field.target = self
      field.action = #selector(finishText)
      addSubview(field)
      input = field
      window?.makeFirstResponder(field)
    } else {
      draft = Annotation(tool: tool, start: p, end: p, color: ink, width: width * scale)
    }
  }
  override func mouseDragged(with event: NSEvent) {
    guard !isBusy else { return }
    let p = point(event)
    if let drag {
      document.selection = drag.update(p, bounds: document.bounds)
      hovered = nil
      onChange?()
    } else if draft != nil {
      let p = CGPoint(
        x: min(max(p.x, document.selection.minX), document.selection.maxX),
        y: min(max(p.y, document.selection.minY), document.selection.maxY))
      draft?.end = p
      draft?.points.append(p)
    }
    needsDisplay = true
  }
  override func mouseUp(with event: NSEvent) {
    guard !isBusy else { return }
    if let drag {
      let p = point(event)
      if case .create = drag, hypot(p.x - downPoint.x, p.y - downPoint.y) < 3 * scale,
        usesBoundaryDetection, let candidate = hovered
      {
        document.selection = candidate
      } else {
        document.selection = drag.update(p, bounds: document.bounds)
      }
      self.drag = nil
      hovered = nil
      onChange?()
    } else if let draft {
      document.append(draft)
      self.draft = nil
      changed()
    }
    needsDisplay = true
  }
  @objc private func finishText() {
    commitText()
    window?.makeFirstResponder(self)
  }
  func commitText() {
    guard let input else { return }
    if !input.stringValue.isEmpty {
      document.append(
        Annotation(
          tool: .text, start: textOrigin, end: textOrigin, color: textColor, width: textWidth,
          text: input.stringValue))
    }
    input.removeFromSuperview()
    self.input = nil
    changed()
  }
  func changed() {
    revision += 1
    needsDisplay = true
    onChange?()
  }
  override func performKeyEquivalent(with event: NSEvent) -> Bool {
    if input != nil { return super.performKeyEquivalent(with: event) }
    guard event.modifierFlags.contains(.command) else {
      return super.performKeyEquivalent(with: event)
    }
    switch event.charactersIgnoringModifiers?.lowercased() {
    case "z":
      if event.modifierFlags.contains(.shift) { document.redo() } else { document.undo() }
      changed()
    case "c": onAction?("copy")
    case "s": onAction?("save")
    default: return super.performKeyEquivalent(with: event)
    }
    return true
  }
  override func keyDown(with event: NSEvent) {
    switch event.keyCode {
    case 53: onAction?("cancel")
    case 36, 76: onAction?("copy")
    default:
      switch event.charactersIgnoringModifiers?.lowercased() {
      case "p": onAction?("pin")
      case "o": onAction?("ocr")
      case "i":
        commitText()
        tool = .color
        onChange?()
      case "v":
        commitText()
        tool = .select
        onChange?()
      default: super.keyDown(with: event)
      }
    }
  }
}
