import AppKit
import CoreImage

public enum Tool: String, CaseIterable {
  case select, rectangle, ellipse, line, arrow, pen, highlighter, text, mosaic, block, color
  public var title: String {
    switch self {
    case .select: return "调整选区"
    case .rectangle: return "矩形"
    case .ellipse: return "椭圆"
    case .line: return "直线"
    case .arrow: return "箭头"
    case .pen: return "画笔"
    case .highlighter: return "荧光笔"
    case .text: return "文字"
    case .mosaic: return "马赛克"
    case .block: return "遮挡"
    case .color: return "取色"
    }
  }
  public var symbol: String {
    switch self {
    case .select: return "viewfinder"
    case .rectangle: return "rectangle"
    case .ellipse: return "circle"
    case .line: return "line.diagonal"
    case .arrow: return "arrow.up.right"
    case .pen: return "pencil.tip"
    case .highlighter: return "highlighter"
    case .text: return "textformat"
    case .mosaic: return "square.grid.3x3.fill"
    case .block: return "square.fill"
    case .color: return "eyedropper"
    }
  }
}
public struct Annotation {
  public var tool: Tool
  public var start: CGPoint, end: CGPoint
  public var points: [CGPoint]
  public var color: NSColor
  public var width: CGFloat
  public var text: String
  public var rect: CGRect { .between(start, end) }
  public init(
    tool: Tool, start: CGPoint, end: CGPoint, points: [CGPoint] = [], color: NSColor = .systemRed,
    width: CGFloat = 3, text: String = ""
  ) {
    self.tool = tool
    self.start = start
    self.end = end
    self.points = points
    self.color = color
    self.width = width
    self.text = text
  }
  public var isValid: Bool {
    switch tool {
    case .select, .color: return false
    case .text: return !text.isEmpty
    case .pen, .highlighter: return true
    case .line, .arrow: return hypot(end.x - start.x, end.y - start.y) >= 2
    default: return rect.width >= 2 && rect.height >= 2
    }
  }
}
public final class CaptureDocument {
  public let image: CGImage
  public var selection: CGRect
  public private(set) var annotations: [Annotation] = []
  private var future: [Annotation] = []
  public var canUndo: Bool { !annotations.isEmpty }
  public var canRedo: Bool { !future.isEmpty }
  public var bounds: CGRect { CGRect(x: 0, y: 0, width: image.width, height: image.height) }
  public var crop: CGRect { selection.integral.intersection(bounds) }
  public init(image: CGImage, selectAll: Bool = false) {
    self.image = image
    selection = selectAll ? CGRect(x: 0, y: 0, width: image.width, height: image.height) : .zero
  }
  public func append(_ item: Annotation) {
    guard item.isValid else { return }
    annotations.append(item)
    future = []
  }
  public func undo() { if let item = annotations.popLast() { future.append(item) } }
  public func redo() { if let item = future.popLast() { annotations.append(item) } }
  public func export() -> CGImage? {
    let rect = crop
    guard !rect.isNull, rect.width >= 1, rect.height >= 1,
      let context = CGContext(
        data: nil, width: Int(rect.width), height: Int(rect.height), bitsPerComponent: 8,
        bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return nil }
    context.translateBy(x: -rect.minX, y: rect.height + rect.minY)
    context.scaleBy(x: 1, y: -1)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
    Renderer.drawImage(image, in: bounds)
    for item in annotations { Renderer.draw(item, original: image) }
    NSGraphicsContext.restoreGraphicsState()
    return context.makeImage()
  }
}
public enum Renderer {
  private static let ci = CIContext(options: [.cacheIntermediates: false])
  public static func drawImage(_ image: CGImage, in rect: CGRect) {
    NSImage(cgImage: image, size: rect.size).draw(
      in: rect, from: .zero, operation: .copy, fraction: 1,
      respectFlipped: true, hints: [.interpolation: NSImageInterpolation.none])
  }
  public static func draw(_ item: Annotation, original: CGImage) {
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    item.color.setStroke()
    item.color.setFill()
    let path = NSBezierPath()
    path.lineWidth = item.width
    path.lineCapStyle = .round
    path.lineJoinStyle = .round
    switch item.tool {
    case .select, .color: return
    case .rectangle, .ellipse:
      let shape =
        item.tool == .rectangle ? NSBezierPath(rect: item.rect) : NSBezierPath(ovalIn: item.rect)
      shape.lineWidth = item.width
      shape.stroke()
    case .line, .arrow:
      path.move(to: item.start)
      path.line(to: item.end)
      path.stroke()
      if item.tool == .arrow {
        let a = atan2(item.end.y - item.start.y, item.end.x - item.start.x)
        let length = max(12, item.width * 4)
        path.removeAllPoints()
        path.move(
          to: CGPoint(
            x: item.end.x - length * cos(a - .pi / 6), y: item.end.y - length * sin(a - .pi / 6)))
        path.line(to: item.end)
        path.line(
          to: CGPoint(
            x: item.end.x - length * cos(a + .pi / 6), y: item.end.y - length * sin(a + .pi / 6)))
        path.stroke()
      }
    case .pen, .highlighter:
      if item.tool == .highlighter {
        item.color.withAlphaComponent(0.32).setStroke()
        path.lineWidth = item.width * 6
      }
      path.move(to: item.start)
      for point in item.points { path.line(to: point) }
      if item.points.isEmpty { path.line(to: CGPoint(x: item.start.x + 0.1, y: item.start.y)) }
      path.stroke()
    case .text:
      (item.text as NSString).draw(
        at: item.start,
        withAttributes: [
          .font: NSFont.systemFont(ofSize: max(16, item.width * 6)), .foregroundColor: item.color,
        ])
    case .block: item.rect.fill()
    case .mosaic:
      let r = item.rect.integral.intersection(
        CGRect(x: 0, y: 0, width: original.width, height: original.height))
      guard !r.isNull, r.width > 0, r.height > 0 else { return }
      let filtered = CIImage(cgImage: original).applyingFilter(
        "CIPixellate", parameters: [kCIInputScaleKey: max(8, item.width * 4)])
      let ciRect = CGRect(
        x: r.minX, y: CGFloat(original.height) - r.maxY, width: r.width, height: r.height)
      if let image = ci.createCGImage(filtered, from: ciRect) {
        // Opaque replacement also covers any earlier annotations in the region.
        Renderer.drawImage(image, in: r)
      }
    }
  }
}
