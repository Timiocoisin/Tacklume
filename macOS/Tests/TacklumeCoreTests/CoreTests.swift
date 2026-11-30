import AppKit
import Testing

@testable import TacklumeCore

@Suite(.serialized) @MainActor
struct CoreTests {
  func patterned(_ w: Int = 160, _ h: Int = 240, offset: Int = 0, header: Int = 0, footer: Int = 0)
    -> CGImage
  {
    var bytes = [UInt8](repeating: 255, count: w * h * 4)
    for y in 0..<h {
      for x in 0..<w {
        let sy = y < header ? y : (y >= h - footer ? 10000 + y : y + offset)
        var seed = UInt64((sy + 1) * 19391 + (x + 1) * 7919)
        seed = (seed ^ (seed >> 13)) &* 1_274_126_177
        let i = (y * w + x) * 4
        bytes[i] = UInt8(truncatingIfNeeded: seed)
        bytes[i + 1] = UInt8(truncatingIfNeeded: seed >> 8)
        bytes[i + 2] = UInt8(truncatingIfNeeded: seed >> 16)
      }
    }
    return Raster(width: w, height: h, bytes: bytes).image
  }
  @Test func rasterAndPNGPreserveOrientationAndCorners() throws {
    let image = patterned(80, 60)
    let source = Raster(image: image)
    let exported = try #require(CaptureDocument(image: image, selectAll: true).export())
    let roundtrip = Raster(image: exported)
    for p in [(0, 0), (79, 0), (0, 59), (79, 59), (23, 17)] {
      #expect(source.pixel(x: p.0, y: p.1) == roundtrip.pixel(x: p.0, y: p.1))
    }
    let data = try ImageOutput.png(exported)
    let decoded = try #require(NSBitmapImageRep(data: data)?.cgImage)
    #expect(decoded.width == 80)
    #expect(decoded.height == 60)
    #expect(Raster(image: decoded).pixel(x: 23, y: 17) == source.pixel(x: 23, y: 17))
    #expect(source.pixel(x: -1, y: 0) == nil)
    #expect(source.pixel(x: 80, y: 0) == nil)
    #expect(
      Raster(width: 1, height: 1, bytes: [255, 128, 0, 255]).pixel(x: 0, y: 0)?.hex == "#FF8000")
  }
  @Test func cropAndRounding() throws {
    let image = patterned(80, 60)
    let document = CaptureDocument(image: image)
    document.selection = CGRect(x: 10.2, y: 12.2, width: 20.1, height: 10.1)
    let out = try #require(document.export())
    #expect(out.width == 21)
    #expect(out.height == 11)
    #expect(Raster(image: out).pixel(x: 0, y: 0) == Raster(image: image).pixel(x: 10, y: 12))
    document.selection = CGRect(x: -10, y: -10, width: 20, height: 20)
    #expect(document.export()?.width == 10)
    document.selection = .zero
    #expect(document.export() == nil)
  }
  @Test func selectionCreationMovementAndAllHandles() throws {
    let bounds = CGRect(x: 0, y: 0, width: 200, height: 100)
    let r = SelectionDrag.create(CGPoint(x: 100, y: 80)).update(
      CGPoint(x: 20, y: 10), bounds: bounds)
    #expect(r == CGRect(x: 20, y: 10, width: 80, height: 70))
    let moved = SelectionDrag.move(CGPoint(x: 30, y: 20), r).update(
      CGPoint(x: 500, y: 500), bounds: bounds)
    #expect(moved == CGRect(x: 120, y: 30, width: 80, height: 70))
    for i in 0..<8 {
      let drag = SelectionDrag.begin(SelectionDrag.handles(r)[i], rect: r, tolerance: 2)
      if case .resize(let index, _) = drag {
        #expect(index == i)
      } else {
        Issue.record("Handle not selected")
      }
      let changed = drag.update(CGPoint(x: 0, y: 0), bounds: bounds)
      #expect(changed.width >= 0)
      #expect(bounds.contains(changed))
    }
  }
  @Test func everyAnnotationAndHistory() throws {
    let image = patterned(200, 150)
    let document = CaptureDocument(image: image, selectAll: true)
    let baseline = try ImageOutput.png(image)
    for tool in Tool.allCases where ![.select, .color].contains(tool) {
      document.append(
        Annotation(
          tool: tool, start: CGPoint(x: 20, y: 20), end: CGPoint(x: 130, y: 100),
          points: [CGPoint(x: 50, y: 50), CGPoint(x: 120, y: 70)], color: .red, width: 4,
          text: "你好 Tacklume"))
      let exported = try #require(document.export())
      #expect(try ImageOutput.png(exported) != baseline, "Tool: \(tool)")
      document.undo()
      #expect(!document.canUndo)
      #expect(document.canRedo)
      document.redo()
      #expect(document.canUndo)
      document.undo()
    }
    document.append(
      Annotation(tool: .block, start: .zero, end: CGPoint(x: 40, y: 40), color: .blue))
    #expect(!document.canRedo)
    let exported = try #require(document.export())
    #expect(Raster(image: exported).pixel(x: 10, y: 10)?.hex == "#0000FF")
  }
  @Test func boundaryFrontWindowAndManualFallback() {
    let front = CGRect(x: 10, y: 10, width: 100, height: 100)
    let back = CGRect(x: 0, y: 0, width: 500, height: 500)
    #expect(
      BoundarySelection.candidate(
        at: CGPoint(x: 50, y: 50), windows: [front, back], rectangles: [], bounds: back) == front)
    #expect(
      BoundarySelection.candidate(
        at: CGPoint(x: 600, y: 500), windows: [front, back], rectangles: [], bounds: back) == nil)
    let panel = CGRect(x: 20, y: 20, width: 40, height: 40)
    #expect(
      BoundarySelection.candidate(
        at: CGPoint(x: 30, y: 30), windows: [front], rectangles: [panel], bounds: back) == panel)
  }
  @Test func stitchVariableStepsDuplicatesAndFooter() throws {
    for fixed in [false, true] {
      let header = fixed ? 18 : 0
      let footer = fixed ? 15 : 0
      let first = patterned(offset: 0, header: header, footer: footer)
      let stitch = try ScrollStitcher(first: first)
      #expect(stitch.append(first) == .unchanged)
      #expect(stitch.append(patterned(offset: 43, header: header, footer: footer)) == .appended(43))
      #expect(
        stitch.append(patterned(offset: 111, header: header, footer: footer)) == .appended(68))
      #expect(stitch.height == 351)
      let output = Raster(image: stitch.image)
      #expect(output.pixel(x: 70, y: 30) == Raster(image: first).pixel(x: 70, y: 30))
      #expect(
        output.pixel(x: 70, y: 300)
          == Raster(image: patterned(offset: 111, header: header, footer: footer)).pixel(
            x: 70, y: 189))
      #expect(stitch.append(patterned(offset: 43, header: header, footer: footer)) == .reverse)
    }
  }
  @Test func stitchRejectsUnmatchedAmbiguousAndLimits() throws {
    let stitch = try ScrollStitcher(first: patterned(), maxPixels: 160 * 260)
    #expect(stitch.append(patterned(offset: 43)) == .limit)
    #expect(stitch.height == 240)
    #expect(stitch.append(patterned(offset: 500)) == .uncertain)
    func repetitive(_ offset: Int) -> CGImage {
      var bytes = [UInt8](repeating: 255, count: 160 * 240 * 4)
      for y in 0..<240 {
        for x in 0..<160 {
          for c in 0..<3 { bytes[(y * 160 + x) * 4 + c] = UInt8(((y + offset) % 20) * 10) }
        }
      }
      return Raster(width: 160, height: 240, bytes: bytes).image
    }
    let ambiguous = try ScrollStitcher(first: repetitive(0))
    #expect(ambiguous.append(repetitive(7)) == .uncertain)
  }
  @Test func visionFindsRectangleBoundary() throws {
    let image = NSImage(size: NSSize(width: 800, height: 600), flipped: true) { rect in
      NSColor.white.setFill()
      rect.fill()
      NSColor.black.setFill()
      CGRect(x: 100, y: 80, width: 500, height: 360).fill()
      NSColor.white.setFill()
      CGRect(x: 108, y: 88, width: 484, height: 344).fill()
      return true
    }
    let cg = try #require(image.cgImage(forProposedRect: nil, context: nil, hints: nil))
    let rectangles = Recognition.rectangles(in: cg)
    #expect(
      rectangles.contains {
        abs($0.minX - 100) < 15 && abs($0.minY - 80) < 15
          && abs($0.width - 500) < 25 && abs($0.height - 360) < 25
      })
  }
  @Test func englishChineseOCRAndEmptyImage() throws {
    let image = NSImage(size: NSSize(width: 1000, height: 300), flipped: true) { rect in
      NSColor.white.setFill()
      rect.fill()
      ("Tacklume SCREENSHOT 2026\n截图文字识别测试" as NSString).draw(
        at: CGPoint(x: 40, y: 40),
        withAttributes: [
          .font: NSFont.systemFont(ofSize: 42), .foregroundColor: NSColor.black,
        ])
      return true
    }
    let cg = try #require(image.cgImage(forProposedRect: nil, context: nil, hints: nil))
    let result = try Recognition.text(in: cg)
    #expect(result.contains("Tacklume"), "\(result)")
    #expect(result.contains("2026"), "\(result)")
    #expect(result.contains("截图"), "\(result)")
    let blank = Raster(
      width: 200, height: 100, bytes: [UInt8](repeating: 255, count: 200 * 100 * 4)
    ).image
    #expect(try Recognition.text(in: blank) == "")
  }
}
