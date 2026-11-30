import AppKit

public struct Pixel: Equatable {
  public let r: UInt8, g: UInt8, b: UInt8
  public var hex: String { String(format: "#%02X%02X%02X", r, g, b) }
  public var rgb: String { "RGB(\(r), \(g), \(b))" }
  public var color: NSColor {
    NSColor(srgbRed: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255, alpha: 1)
  }
}

public struct Raster {
  public let width: Int, height: Int
  public private(set) var bytes: [UInt8]
  public init(image: CGImage) {
    width = image.width
    height = image.height
    bytes = [UInt8](repeating: 0, count: width * height * 4)
    bytes.withUnsafeMutableBytes { buffer in
      let context = CGContext(
        data: buffer.baseAddress, width: width, height: height,
        bitsPerComponent: 8, bytesPerRow: width * 4,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
      context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    }
  }
  public init(width: Int, height: Int, bytes: [UInt8]) {
    precondition(width > 0 && height > 0 && bytes.count == width * height * 4)
    self.width = width
    self.height = height
    self.bytes = bytes
  }
  public func pixel(x: Int, y: Int) -> Pixel? {
    guard x >= 0, x < width, y >= 0, y < height else { return nil }
    let i = (y * width + x) * 4
    let alpha = Double(bytes[i + 3])
    func unpremultiply(_ n: UInt8) -> UInt8 {
      alpha == 0 ? 0 : UInt8(min(255, (Double(n) * 255 / alpha).rounded()))
    }
    return Pixel(
      r: unpremultiply(bytes[i]), g: unpremultiply(bytes[i + 1]), b: unpremultiply(bytes[i + 2]))
  }
  public var image: CGImage {
    let data = Data(bytes) as CFData
    return CGImage(
      width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
      bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
      bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
      provider: CGDataProvider(data: data)!, decode: nil, shouldInterpolate: false,
      intent: .defaultIntent)!
  }
}

public enum ImageOutput {
  public static func png(_ image: CGImage) throws -> Data {
    guard let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
    else {
      throw FeatureError.message("PNG 编码失败")
    }
    return data
  }
  @discardableResult public static func copy(_ image: CGImage) -> Bool {
    let board = NSPasteboard.general
    board.clearContents()
    guard let data = try? png(image) else { return false }
    // PNG preserves the backing pixel dimensions rather than the display point size.
    let item = NSPasteboardItem()
    item.setData(data, forType: .png)
    if let tiff = NSBitmapImageRep(cgImage: image).tiffRepresentation {
      item.setData(tiff, forType: .tiff)
    }
    return board.writeObjects([item])
  }
}
public enum FeatureError: LocalizedError {
  case message(String)
  public var errorDescription: String? {
    if case .message(let message) = self { return message }
    return nil
  }
}
extension CGRect {
  public static func between(_ a: CGPoint, _ b: CGPoint) -> CGRect {
    CGRect(x: min(a.x, b.x), y: min(a.y, b.y), width: abs(a.x - b.x), height: abs(a.y - b.y))
  }
}
