import AppKit
import TacklumeCore

@MainActor
final class ScrollCapture: NSObject {
  private let service: CaptureService
  private let snapshot: Snapshot
  private let rect: CGRect
  private let stitcher: ScrollStitcher
  private var panel: NSPanel?
  private let label = NSTextField(labelWithString: "向下滚动目标窗口，停稳后自动拼接")
  private var task: Task<Void, Never>?
  private var cancelled = false
  private var probe: Raster?
  private var paused = false
  var onFinish: ((CGImage?) -> Void)?
  init(service: CaptureService, snapshot: Snapshot, rect: CGRect) throws {
    self.service = service
    self.snapshot = snapshot
    self.rect = rect
    guard let first = snapshot.image.cropping(to: rect) else { throw FeatureError.message("选区无效") }
    stitcher = try ScrollStitcher(first: first)
  }
  func start() {
    let done = NSButton(title: "完成", target: self, action: #selector(finish))
    let pause = NSButton(title: "暂停", target: self, action: #selector(togglePause(_:)))
    let cancel = NSButton(title: "取消", target: self, action: #selector(cancel))
    let stack = NSStackView(views: [label, pause, cancel, done])
    stack.spacing = 10
    stack.edgeInsets = NSEdgeInsets(top: 10, left: 12, bottom: 10, right: 12)
    let size = stack.fittingSize
    let screen = snapshot.screen.frame
    let scale = CGFloat(snapshot.image.width) / screen.width
    let selected = CGRect(
      x: screen.minX + rect.minX / scale, y: screen.maxY - rect.maxY / scale,
      width: rect.width / scale, height: rect.height / scale)
    // Prefer space outside the sampling area; all own windows are also excluded by the capture service.
    let y =
      selected.minY - size.height - 10 >= screen.minY
      ? selected.minY - size.height - 10 : min(screen.maxY - size.height - 8, selected.maxY + 10)
    let panel = NSPanel(
      contentRect: CGRect(
        x: min(max(screen.minX + 8, selected.midX - size.width / 2), screen.maxX - size.width - 8),
        y: max(screen.minY + 8, y), width: size.width, height: size.height),
      styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    panel.level = .floating
    panel.isReleasedWhenClosed = false
    panel.hasShadow = true
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
    panel.contentView = stack
    self.panel = panel
    panel.orderFrontRegardless()
    task = Task { [weak self] in
      // Allow the overlay dismissal and the target application's first repaint.
      try? await Task.sleep(nanoseconds: 400_000_000)
      while !Task.isCancelled {
        guard let self, !self.cancelled else { return }
        if !self.paused { await self.sample() }
        try? await Task.sleep(nanoseconds: 350_000_000)
      }
    }
  }
  private func sample() async {
    do {
      let image = try await service.region(
        displayID: snapshot.displayID, rect: rect,
        expectedSize: CGSize(width: snapshot.image.width, height: snapshot.image.height))
      guard !cancelled, !Task.isCancelled else { return }
      let raster = Raster(image: image)
      guard let probe, stable(probe, raster) else {
        self.probe = raster
        return
      }
      self.probe = raster
      let result = await Task.detached { [stitcher] in stitcher.append(image) }.value
      guard !cancelled, !Task.isCancelled else { return }
      switch result {
      case .appended:
        label.stringValue = "已拼接 \(stitcher.frameCount) 帧 · \(stitcher.width) × \(stitcher.height)"
      case .unchanged: break
      case .reverse: label.stringValue = "检测到向上滚动，请回到已截图位置继续向下"
      case .uncertain: label.stringValue = "无法可靠匹配，请减小滚动幅度；已有内容保留"
      case .limit:
        paused = true
        label.stringValue = "已达到图片大小上限，请点击完成"
      }
    } catch {
      paused = true
      label.stringValue = "采集失败：\(error.localizedDescription)"
    }
  }
  private func stable(_ a: Raster, _ b: Raster) -> Bool {
    guard a.width == b.width, a.height == b.height else { return false }
    var difference = 0
    var count = 0
    for y in stride(from: 0, to: a.height, by: max(1, a.height / 40)) {
      for x in stride(from: 0, to: a.width, by: max(1, a.width / 32)) {
        let i = (y * a.width + x) * 4
        for c in 0..<3 {
          difference += abs(Int(a.bytes[i + c]) - Int(b.bytes[i + c]))
          count += 1
        }
      }
    }
    return Double(difference) / Double(max(1, count) * 255) < 0.003
  }
  @objc private func togglePause(_ sender: NSButton) {
    paused.toggle()
    sender.title = paused ? "继续" : "暂停"
    probe = nil
  }
  @objc private func finish() {
    // Await an in-flight append before reading the accumulated image.
    cancelled = true
    task?.cancel()
    panel?.close()
    let running = task
    Task { [self] in
      await running?.value
      onFinish?(stitcher.image)
    }
  }
  @objc func cancel() {
    cancelled = true
    task?.cancel()
    panel?.close()
    onFinish?(nil)
  }
}
