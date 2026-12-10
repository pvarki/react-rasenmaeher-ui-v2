import Capacitor
import UIKit

/// Keeps the app content out of the app switcher preview. Screenshots stay available.
@objc(PrivacyCoverPlugin)
public class PrivacyCoverPlugin: CAPPlugin, CAPBridgedPlugin {
  public let identifier = "PrivacyCoverPlugin"
  public let jsName = "PrivacyCover"
  public let pluginMethods: [CAPPluginMethod] = [
    CAPPluginMethod(name: "setColor", returnType: CAPPluginReturnPromise)
  ]
  private let cover = UIView()
  private var observers: [NSObjectProtocol] = []

  override public func load() {
    DispatchQueue.main.async { [self] in
      // The icon is the app icon of the host app, from the first icon file in its Info.plist.
      let icons = Bundle.main.infoDictionary?["CFBundleIcons"] as? [String: Any]
      let files =
        (icons?["CFBundlePrimaryIcon"] as? [String: Any])?["CFBundleIconFiles"] as? [String]
      let icon = UIImageView(image: files?.last.flatMap { UIImage(named: $0) })
      icon.layer.cornerRadius = 22
      icon.clipsToBounds = true
      icon.translatesAutoresizingMaskIntoConstraints = false
      cover.backgroundColor = .black
      cover.isHidden = true
      cover.addSubview(icon)
      NSLayoutConstraint.activate([
        icon.centerXAnchor.constraint(equalTo: cover.centerXAnchor),
        icon.centerYAnchor.constraint(equalTo: cover.centerYAnchor),
        icon.widthAnchor.constraint(equalToConstant: 96),
        icon.heightAnchor.constraint(equalToConstant: 96),
      ])
      // iOS takes the app switcher snapshot after the scene resigns active.
      let center = NotificationCenter.default
      observers = [
        center.addObserver(forName: UIScene.willDeactivateNotification, object: nil, queue: .main) {
          [self] _ in show(true)
        },
        center.addObserver(forName: UIScene.didActivateNotification, object: nil, queue: .main) {
          [self] _ in show(false)
        },
      ]
    }
  }

  @objc func setColor(_ call: CAPPluginCall) {
    let rgb = call.getInt("color") ?? 0
    DispatchQueue.main.async { [self] in
      cover.backgroundColor = UIColor(
        red: CGFloat(rgb >> 16 & 0xFF) / 255, green: CGFloat(rgb >> 8 & 0xFF) / 255,
        blue: CGFloat(rgb & 0xFF) / 255, alpha: 1)
      call.resolve()
    }
  }

  private func show(_ visible: Bool) {
    guard let host = bridge?.viewController?.view else { return }
    if visible {
      cover.frame = host.bounds
      cover.autoresizingMask = [.flexibleWidth, .flexibleHeight]
      host.addSubview(cover)
      host.bringSubviewToFront(cover)
    }
    cover.isHidden = !visible
  }
}
