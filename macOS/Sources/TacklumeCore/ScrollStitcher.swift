import CoreGraphics
import Foundation

public enum StitchResult: Equatable {
  case appended(Int)
  case unchanged, reverse, uncertain, limit
}

// Stateful, conservative vertical stitcher. All coordinates and offsets are pixels.
public final class ScrollStitcher {
  private var previous: Raster
  private var output: [UInt8]
  public let width: Int
  public private(set) var height: Int
  public private(set) var frameCount = 1
  public let maxPixels: Int
  public init(first: CGImage, maxPixels: Int = 32_000_000) throws {
    guard first.width * first.height <= maxPixels else {
      throw FeatureError.message("选区过大，请缩小后再开始长截图")
    }
    previous = Raster(image: first)
    output = previous.bytes
    width = first.width
    height = first.height
    self.maxPixels = maxPixels
  }
  public var image: CGImage { Raster(width: width, height: height, bytes: output).image }

  public func append(_ image: CGImage) -> StitchResult {
    guard image.width == width, image.height == previous.height else { return .uncertain }
    let next = Raster(image: image)
    let h = previous.height
    guard h >= 48, width >= 24 else { return .uncertain }
    let xs = Array(stride(from: width / 8, to: width - width / 8, by: max(1, width / 48)))
    func rowError(_ a: Raster, _ ay: Int, _ b: Raster, _ by: Int) -> Double {
      var total = 0
      for x in xs {
        let ai = (ay * width + x) * 4
        let bi = (by * width + x) * 4
        for c in 0..<3 { total += abs(Int(a.bytes[ai + c]) - Int(b.bytes[bi + c])) }
      }
      return Double(total) / Double(xs.count * 3 * 255)
    }
    let sampleRows = Array(stride(from: 0, to: h, by: max(1, h / 60)))
    let change =
      sampleRows.reduce(0.0) { $0 + rowError(previous, $1, next, $1) } / Double(sampleRows.count)
    if change < 0.002 { return .unchanged }
    // Detect static contiguous headers/footers, bounded to avoid swallowing content.
    var header = 0
    var footer = 0
    while header < h / 4 && rowError(previous, header, next, header) < 0.003 { header += 1 }
    while footer < h / 4 && rowError(previous, h - 1 - footer, next, h - 1 - footer) < 0.003 {
      footer += 1
    }
    let top = max(header, 2)
    let bottom = h - max(footer, 2)
    let minOverlap = max(24, (bottom - top) / 5)
    let maxShift = bottom - top - minOverlap
    guard maxShift >= 2 else { return .uncertain }
    func score(_ shift: Int) -> Double {
      let start = max(top, top - shift)
      let end = min(bottom, bottom - shift)
      guard end - start >= minOverlap else { return 1 }
      var total = 0.0
      var count = 0
      for y in stride(from: start, to: end, by: max(1, (end - start) / 28)) {
        total += rowError(previous, y + shift, next, y)
        count += 1
      }
      return total / Double(max(1, count))
    }
    let candidates = (-maxShift...maxShift).filter { abs($0) >= 2 }.map { ($0, score($0)) }.sorted {
      $0.1 < $1.1
    }
    guard let best = candidates.first, best.1 < 0.035 else { return .uncertain }
    // Reject repetitive patterns that produce equally plausible displacement.
    let competitor = candidates.first { abs($0.0 - best.0) > 3 }
    if let competitor, competitor.1 - best.1 < 0.006 { return .uncertain }
    if best.0 < 0 { return .reverse }
    let shift = best.0
    guard width * (height + shift) <= maxPixels else { return .limit }
    let bytesPerRow = width * 4
    // Remove the previous fixed footer, append newly revealed content and the new footer.
    let oldEnd = (height - footer) * bytesPerRow
    let newStart = (h - footer - shift) * bytesPerRow
    output.removeSubrange(oldEnd..<output.count)
    output.append(contentsOf: next.bytes[newStart..<next.bytes.count])
    height += shift
    frameCount += 1
    previous = next
    return .appended(shift)
  }
}
