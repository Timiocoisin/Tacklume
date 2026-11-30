import AppKit
import ScreenCaptureKit
import TacklumeCore

struct Snapshot {
  let screen: NSScreen
  let displayID: CGDirectDisplayID
  let image: CGImage
  let windowBounds: [CGRect]
}

@MainActor
final class CaptureService {
  func snapshots() async throws -> [Snapshot] {
    let content = try await SCShareableContent.excludingDesktopWindows(
      false, onScreenWindowsOnly: true)
    let mainHeight = NSScreen.screens.first?.frame.maxY ?? 0
    var results: [Snapshot] = []
    for screen in NSScreen.screens {
      guard
        let id = (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?
          .uint32Value,
        let display = content.displays.first(where: { $0.displayID == id })
      else { continue }
      let image = try await capture(
        display: display,
        excluding: content.windows.filter { $0.owningApplication?.processID == getpid() })
      let scale = CGFloat(image.width) / screen.frame.width
      // WindowServer rectangles have a top-left global origin. AppKit's is bottom-left.
      let top = mainHeight - screen.frame.maxY
      let windows = content.windows.filter {
        $0.isOnScreen && $0.windowLayer == 0 && $0.owningApplication?.processID != getpid()
          && $0.frame.width > 40 && $0.frame.height > 40
      }.compactMap { window -> CGRect? in
        let local = CGRect(
          x: (window.frame.minX - screen.frame.minX) * scale,
          y: (window.frame.minY - top) * scale, width: window.frame.width * scale,
          height: window.frame.height * scale
        )
        .intersection(CGRect(x: 0, y: 0, width: image.width, height: image.height))
        return local.isNull ? nil : local
      }
      results.append(Snapshot(screen: screen, displayID: id, image: image, windowBounds: windows))
    }
    guard !results.isEmpty else { throw FeatureError.message("未找到可截图的显示器") }
    return results
  }
  func region(displayID: CGDirectDisplayID, rect: CGRect, expectedSize: CGSize) async throws
    -> CGImage
  {
    let content = try await SCShareableContent.excludingDesktopWindows(
      false, onScreenWindowsOnly: true)
    guard let display = content.displays.first(where: { $0.displayID == displayID }) else {
      throw FeatureError.message("显示器已断开，请重新选择区域")
    }
    let image = try await capture(
      display: display,
      excluding: content.windows.filter { $0.owningApplication?.processID == getpid() })
    guard image.width == Int(expectedSize.width), image.height == Int(expectedSize.height),
      let cropped = image.cropping(to: rect)
    else {
      throw FeatureError.message("显示器尺寸已变化，请重新开始长截图")
    }
    return cropped
  }
  private func capture(display: SCDisplay, excluding: [SCWindow]) async throws -> CGImage {
    let configuration = SCStreamConfiguration()
    let screen = NSScreen.screens.first {
      ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value
        == display.displayID
    }
    let scale = screen?.backingScaleFactor ?? 1
    configuration.width = Int((screen?.frame.width ?? CGFloat(display.width)) * scale)
    configuration.height = Int((screen?.frame.height ?? CGFloat(display.height)) * scale)
    configuration.showsCursor = false
    configuration.pixelFormat = kCVPixelFormatType_32BGRA
    return try await SCScreenshotManager.captureImage(
      contentFilter: SCContentFilter(display: display, excludingWindows: excluding),
      configuration: configuration)
  }
}
