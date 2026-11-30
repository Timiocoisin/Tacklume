import Foundation

public enum SelectionDrag {
  case create(CGPoint)
  case move(CGPoint, CGRect)
  case resize(Int, CGRect)
  public static func handles(_ r: CGRect) -> [CGPoint] {
    [
      CGPoint(x: r.minX, y: r.minY), CGPoint(x: r.midX, y: r.minY), CGPoint(x: r.maxX, y: r.minY),
      CGPoint(x: r.maxX, y: r.midY),
      CGPoint(x: r.maxX, y: r.maxY), CGPoint(x: r.midX, y: r.maxY), CGPoint(x: r.minX, y: r.maxY),
      CGPoint(x: r.minX, y: r.midY),
    ]
  }
  public static func begin(_ p: CGPoint, rect: CGRect, tolerance: CGFloat) -> SelectionDrag {
    if rect.width > 0 && rect.height > 0 {
      for (i, h) in handles(rect).enumerated()
      where abs(p.x - h.x) <= tolerance && abs(p.y - h.y) <= tolerance { return .resize(i, rect) }
      if rect.contains(p) { return .move(p, rect) }
    }
    return .create(p)
  }
  public func update(_ point: CGPoint, bounds: CGRect) -> CGRect {
    let p = CGPoint(
      x: min(max(point.x, bounds.minX), bounds.maxX), y: min(max(point.y, bounds.minY), bounds.maxY)
    )
    switch self {
    case .create(let origin): return .between(origin, p).intersection(bounds)
    case .move(let origin, let r):
      return CGRect(
        x: min(max(r.minX + p.x - origin.x, bounds.minX), bounds.maxX - r.width),
        y: min(max(r.minY + p.y - origin.y, bounds.minY), bounds.maxY - r.height), width: r.width,
        height: r.height)
    case .resize(let i, let r):
      var l = r.minX
      var t = r.minY
      var right = r.maxX
      var b = r.maxY
      if [0, 6, 7].contains(i) { l = p.x }
      if [2, 3, 4].contains(i) { right = p.x }
      if [0, 1, 2].contains(i) { t = p.y }
      if [4, 5, 6].contains(i) { b = p.y }
      return .between(CGPoint(x: l, y: t), CGPoint(x: right, y: b))
    }
  }
}
public enum BoundarySelection {
  // Window candidates are in front-to-back order. Rectangles supplement empty space.
  public static func candidate(
    at point: CGPoint, windows: [CGRect], rectangles: [CGRect], bounds: CGRect
  ) -> CGRect? {
    if let window = windows.first(where: { $0.contains(point) }) {
      let inside = rectangles.filter { window.contains($0) && $0.contains(point) }
        .min(by: { $0.width * $0.height < $1.width * $1.height })
      return (inside ?? window).intersection(bounds)
    }
    return rectangles.filter { $0.contains(point) }.min(by: {
      $0.width * $0.height < $1.width * $1.height
    })?.intersection(bounds)
  }
}
