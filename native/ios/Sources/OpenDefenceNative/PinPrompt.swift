import UIKit

/// The PIN prompt of the security key. A YubiKey is also a USB keyboard, so iOS hides its own
/// keyboard. The prompt has keys.
// shortcut: English only and digits only, though PIV allows any ASCII PIN. Translate it and add letters when the security key leaves the prototype stage.
final class PinPrompt: UIViewController {
  /// A PIV PIN has at most 8 characters. The field takes a few more, so a wrong PIN is not cut
  /// to a valid length.
  private static let limit = 16
  private let message: String
  private let done: (String?) -> Void
  private let field = UILabel()
  private(set) var entered = ""
  private var answered = false

  init(message: String, done: @escaping (String?) -> Void) {
    self.message = message
    self.done = done
    super.init(nibName: nil, bundle: nil)
    modalPresentationStyle = .overFullScreen
    modalTransitionStyle = .crossDissolve
  }

  required init?(coder: NSCoder) { nil }

  /// Ask the user for the PIN. Return nil if the user cancels or no window can show the prompt.
  /// Never call this on the main thread: it waits for the answer.
  static func ask(_ message: String, on host: UIViewController?) -> String? {
    guard !Thread.isMainThread else { return nil }
    var answer: String?
    let finished = DispatchSemaphore(value: 0)
    DispatchQueue.main.async {
      guard var top = host, top.viewIfLoaded?.window != nil else {
        finished.signal()
        return
      }
      while let presented = top.presentedViewController, !presented.isBeingDismissed {
        top = presented
      }
      top.present(
        PinPrompt(message: message) {
          answer = $0
          finished.signal()
        }, animated: true)
    }
    finished.wait()
    return answer
  }

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = UIColor.black.withAlphaComponent(0.4)
    view.accessibilityViewIsModal = true

    let title = UILabel()
    title.text = "Security key"
    title.font = .preferredFont(forTextStyle: .headline)
    let text = UILabel()
    text.text = message
    text.numberOfLines = 0
    text.font = .preferredFont(forTextStyle: .body)
    field.text = " "
    field.font = .monospacedSystemFont(ofSize: 28, weight: .regular)
    field.textAlignment = .center
    field.accessibilityLabel = "PIN"

    let keys = UIStackView()
    keys.axis = .vertical
    keys.distribution = .fillEqually
    for row in [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"], ["", "0", "\u{232B}"]] {
      let line = UIStackView(arrangedSubviews: row.map(key))
      line.distribution = .fillEqually
      keys.addArrangedSubview(line)
    }
    let cancel = UIButton(
      configuration: .plain(),
      primaryAction: UIAction(title: "Cancel") { [weak self] _ in self?.finish(nil) })
    let ok = UIButton(
      configuration: .filled(),
      primaryAction: UIAction(title: "OK") { [weak self] _ in self?.finish(self?.entered) })
    let buttons = UIStackView(arrangedSubviews: [cancel, ok])
    buttons.distribution = .fillEqually
    buttons.spacing = 12

    let content = UIStackView(arrangedSubviews: [title, text, field, keys, buttons])
    content.axis = .vertical
    content.spacing = 12
    content.translatesAutoresizingMaskIntoConstraints = false
    let card = UIView()
    card.backgroundColor = .systemBackground
    card.layer.cornerRadius = 14
    card.translatesAutoresizingMaskIntoConstraints = false
    card.addSubview(content)
    view.addSubview(card)
    NSLayoutConstraint.activate([
      card.centerXAnchor.constraint(equalTo: view.centerXAnchor),
      card.centerYAnchor.constraint(equalTo: view.centerYAnchor),
      card.widthAnchor.constraint(equalToConstant: 300),
      keys.heightAnchor.constraint(equalToConstant: 240),
      content.topAnchor.constraint(equalTo: card.topAnchor, constant: 20),
      content.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -16),
      content.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 20),
      content.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -20),
    ])
  }

  override func accessibilityPerformEscape() -> Bool {
    finish(nil)
    return true
  }

  private func key(_ label: String) -> UIButton {
    let button = UIButton(
      configuration: .plain(),
      primaryAction: UIAction(title: label) { [weak self] _ in self?.press(label) })
    button.configuration?.titleTextAttributesTransformer = .init {
      var attributes = $0
      attributes.font = .systemFont(ofSize: 24)
      return attributes
    }
    // A hidden view would leave the stack, so the empty key keeps its place.
    button.isEnabled = !label.isEmpty
    button.isAccessibilityElement = !label.isEmpty
    if label == "\u{232B}" { button.accessibilityLabel = "Delete" }
    return button
  }

  func press(_ key: String) {
    if key == "\u{232B}" {
      _ = entered.popLast()
    } else if entered.count < Self.limit {
      entered += key
    }
    field.text = entered.isEmpty ? " " : String(repeating: "\u{2022}", count: entered.count)
    field.accessibilityValue = "\(entered.count) digits"
  }

  private func finish(_ answer: String?) {
    guard !answered else { return }
    answered = true
    dismiss(animated: true)
    done(answer)
  }
}
