import EnrollmentCore
import Security
import UIKit
import WebKit

private let localSchemes: Set = ["about", "blob", "data", "file", "javascript"]

/// The device certificate of a deployment, ready to answer a client certificate request.
struct BrowserIdentity {
  let identity: SecIdentity
  let tokenTag: Data?
  let certificates: [SecCertificate]
  let issuerNames: [Data]
  /// The name in the certificate. One device can hold an administrator and a user.
  let commonName: String

  init(_ credentials: Credentials, keys: DeviceKeys) throws {
    commonName = credentials.commonName
    certificates = credentials.certificateChain.compactMap {
      SecCertificateCreateWithData(nil, $0 as CFData)
    }
    let rawIssuers = try clientCertificateIssuerNames(chain: credentials.certificateChain)
    // A key on a security key must be the key of the certificate: the user can swap cards.
    guard let leaf = certificates.first, certificates.count == credentials.certificateChain.count,
      let leafKey = SecCertificateCopyKey(leaf).flatMap({
        SecKeyCopyExternalRepresentation($0, nil)
      })
    else { throw EnrollmentError.KeyUnavailable }
    let key: SecKey
    if SecurityKey.isReference(credentials.keyReference) {
      let tag = PIVAccess.tag(
        reference: credentials.keyReference, certificate: SecCertificateCopyData(leaf) as Data)
      tokenTag = tag
      key = try SecurityKey.shared.privateKey(
        credentials.keyReference, tag: tag, expected: leafKey as Data)
    } else {
      tokenTag = nil
      key = try keys.privateKey(reference: credentials.keyReference)
    }
    guard let identity = SecIdentityCreate(nil, leaf, key) else {
      throw EnrollmentError.KeyUnavailable
    }
    self.identity = identity
    // TLS can advertise the original DER names. Apple normalization can change their bytes.
    issuerNames =
      rawIssuers
      + certificates.compactMap { SecCertificateCopyNormalizedIssuerSequence($0) as Data? }
  }
}

/// A page that shows which identity the server sees, and the values that it must show.
struct Probe {
  let url: URL
  let expect: [String: String]
}

/// A view controller for the pages of one deployment, with a bar that returns to the deployment
/// list. It has the device certificate and the website data of the deployment. It has no bridge
/// to the plugins.
@MainActor
final class DeploymentBrowser: UIViewController, WKNavigationDelegate, WKUIDelegate,
  WKDownloadDelegate, UIScrollViewDelegate
{
  let deployment: Deployment
  private let identity: BrowserIdentity
  private let entry: URL
  private let probe: Probe?
  private let signIn: SignInLink?
  private let barLabel: String
  private let onReady: () -> Void
  private let onFailure: () -> Void
  private let onSignInEnd: (URL) -> Void
  private let openDeployments: () -> Void
  private let webView: WKWebView
  private var verified: Bool
  private var entryCommitted = false
  private var closed = false
  private var downloads: [ObjectIdentifier: URL] = [:]
  /// The windows that the pages opened, such as with target=_blank. The main window is `webView`.
  private var windows: [Window] = []
  private lazy var current: WKWebView = webView
  private let pages = UIView()
  private let tabs = UIStackView()
  private let tabArea = UIView()
  private let tabScroll = UIScrollView()
  /// Fades the edges of the tabs where more tabs are out of view.
  private let tabFade = CAGradientLayer()
  private lazy var mainTab = tabButton(deployment.label) { [weak self] in
    guard let self else { return }
    self.show(self.webView)
  }

  /// A window that a page opened, and its tab.
  private struct Window {
    let view: WKWebView
    let tab: UIView
    let title: UIButton
    let observer: NSKeyValueObservation
  }

  init(
    deployment: Deployment, dataStore: WKWebsiteDataStore, identity: BrowserIdentity, entry: URL,
    probe: Probe?, signIn: SignInLink?, barLabel: String, onReady: @escaping () -> Void,
    onFailure: @escaping () -> Void, onSignInEnd: @escaping (URL) -> Void,
    openDeployments: @escaping () -> Void
  ) {
    self.deployment = deployment
    self.identity = identity
    self.entry = entry
    self.probe = probe
    self.signIn = signIn
    self.barLabel = barLabel
    self.onReady = onReady
    self.onFailure = onFailure
    self.onSignInEnd = onSignInEnd
    self.openDeployments = openDeployments
    // A sign-in skips the identity probe, so its page is visible at once.
    verified = probe == nil
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = dataStore
    configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
    // The QR scanner of the approval page shows the camera in the page.
    configuration.allowsInlineMediaPlayback = true
    // shortcut: Use Safari's token until RMAPI recognizes the app user agent.
    let applicationName = configuration.applicationNameForUserAgent ?? "Mobile/15E148"
    configuration.applicationNameForUserAgent = "\(applicationName) Safari/604.1"
    webView = WKWebView(frame: .zero, configuration: configuration)
    super.init(nibName: nil, bundle: nil)
  }

  required init?(coder: NSCoder) { fatalError() }

  override func viewDidLoad() {
    super.viewDidLoad()
    // Use the colours of the shell around the pages, as on Android. The system style can differ.
    let shell = parent?.view.backgroundColor ?? .systemBackground
    view.backgroundColor = shell
    // The bundle stays in view until the first deployment page is ready.
    view.alpha = 0
    view.accessibilityElementsHidden = true

    let color = deployment.uiColor
    let darkText = isLight(color)

    var bar = UIButton.Configuration.plain()
    bar.title = "\(deployment.label) · \(identity.commonName)"
    bar.background.backgroundColor = color
    bar.background.cornerRadius = 0
    bar.baseForegroundColor = darkText ? .black : .white
    bar.titleLineBreakMode = .byTruncatingTail
    bar.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer {
      var attributes = $0
      attributes.font = .systemFont(ofSize: 12)
      return attributes
    }
    let button = UIButton(
      configuration: bar, primaryAction: UIAction { [weak self] _ in self?.openDeployments() })
    button.accessibilityLabel = "\(barLabel): \(deployment.label), \(identity.commonName)"
    // The colour also fills the status bar area above the button.
    let fill = UIView()
    fill.backgroundColor = color
    // The tabs are at the bottom, away from the bar that closes the whole browser.
    let scroll = tabScroll
    scroll.showsHorizontalScrollIndicator = false
    scroll.delegate = self
    scroll.layer.mask = tabFade
    tabFade.startPoint = CGPoint(x: 0, y: 0.5)
    tabFade.endPoint = CGPoint(x: 1, y: 0.5)
    tabs.axis = .horizontal
    tabs.addArrangedSubview(mainTab)
    tabArea.backgroundColor = shell
    tabArea.overrideUserInterfaceStyle = isLight(shell) ? .light : .dark
    tabArea.isHidden = true
    let content = UIStackView(arrangedSubviews: [pages, tabArea])
    content.axis = .vertical
    for item in [fill, button, content, webView, scroll, tabs] {
      item.translatesAutoresizingMaskIntoConstraints = false
    }
    scroll.addSubview(tabs)
    tabArea.addSubview(scroll)
    pages.addSubview(webView)
    view.addSubview(fill)
    view.addSubview(button)
    view.addSubview(content)
    let guide = view.safeAreaLayoutGuide
    NSLayoutConstraint.activate([
      fill.topAnchor.constraint(equalTo: view.topAnchor),
      fill.leadingAnchor.constraint(equalTo: view.leadingAnchor),
      fill.trailingAnchor.constraint(equalTo: view.trailingAnchor),
      fill.bottomAnchor.constraint(equalTo: button.topAnchor),
      button.topAnchor.constraint(equalTo: guide.topAnchor),
      button.leadingAnchor.constraint(equalTo: view.leadingAnchor),
      button.trailingAnchor.constraint(equalTo: view.trailingAnchor),
      button.heightAnchor.constraint(equalToConstant: 28),
      content.topAnchor.constraint(equalTo: button.bottomAnchor),
      content.leadingAnchor.constraint(equalTo: guide.leadingAnchor),
      content.trailingAnchor.constraint(equalTo: guide.trailingAnchor),
      content.bottomAnchor.constraint(equalTo: view.bottomAnchor),
      scroll.topAnchor.constraint(equalTo: tabArea.topAnchor),
      scroll.leadingAnchor.constraint(equalTo: tabArea.leadingAnchor),
      scroll.trailingAnchor.constraint(equalTo: tabArea.trailingAnchor),
      // The tabs stay above the home indicator.
      scroll.bottomAnchor.constraint(equalTo: tabArea.safeAreaLayoutGuide.bottomAnchor),
      scroll.heightAnchor.constraint(equalToConstant: 44),
      tabs.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
      tabs.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
      tabs.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
      tabs.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
      tabs.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor),
    ])
    pin(webView)
    webView.navigationDelegate = self
    webView.uiDelegate = self
    webView.allowsLinkPreview = false
    start()
  }

  private func start() {
    let first =
      probe.map { URLRequest(url: $0.url, cachePolicy: .reloadIgnoringLocalCacheData) }
      ?? URLRequest(url: entry)
    // This browser always has the certificate, so the deployment must not show its handoff page.
    guard let host = URL(string: deployment.origin)?.host,
      let skip = HTTPCookie(properties: [
        .name: "od_skip_handoff", .value: "1", .domain: ".\(host)", .path: "/", .secure: "TRUE",
      ])
    else {
      webView.load(first)
      return
    }
    webView.configuration.websiteDataStore.httpCookieStore.setCookie(skip) { [webView] in
      webView.load(first)
    }
  }

  override func accessibilityPerformEscape() -> Bool {
    openDeployments()
    return true
  }

  func destroy() {
    if identity.tokenTag != nil { PIVAccess.revoke() }
    closed = true
    for window in windows { close(window.view) }
    webView.stopLoading()
    webView.navigationDelegate = nil
    webView.uiDelegate = nil
    willMove(toParent: nil)
    view.removeFromSuperview()
    removeFromParent()
  }

  func webView(
    _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
    decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void
  ) {
    guard let url = action.request.url else {
      decisionHandler(.cancel)
      return
    }
    if let signIn {
      let mainFrame = action.targetFrame?.isMainFrame != false
      let leaves = url.absoluteString.hasPrefix(signIn.redirectUri) || !permits(url)
      // Stop at the client's redirect URI or where the sign-in leaves the deployment.
      if mainFrame, leaves, !closed {
        closed = true
        onSignInEnd(url)
      }
      decisionHandler(leaves ? .cancel : .allow)
      return
    }
    // The deployment page saves a file through a blob: link with the download attribute.
    let blobOrigin =
      url.scheme == "blob" ? URL(string: String(url.absoluteString.dropFirst(5))) : nil
    if verified, action.shouldPerformDownload, permits(blobOrigin ?? url) {
      decisionHandler(.download)
      return
    }
    if !closed, permits(url), action.targetFrame != nil, verified || url == probe?.url {
      decisionHandler(.allow)
      return
    }
    // A new-window link to a deployment host, such as CryptPad, opens in a window of this
    // browser with the certificate. WebKit makes the window through createWebViewWith.
    if !closed, verified, permits(url), action.targetFrame == nil {
      decisionHandler(.allow)
      return
    }
    // Open web links and app links such as tak:// in the app that handles them.
    if verified, action.navigationType == .linkActivated, !permits(url),
      action.targetFrame?.isMainFrame != false,
      let scheme = url.scheme?.lowercased(), !localSchemes.contains(scheme)
    {
      UIApplication.shared.open(url)
    }
    if !verified, action.targetFrame?.isMainFrame == true { fail() }
    decisionHandler(.cancel)
  }

  func webView(
    _ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse,
    decisionHandler: @escaping @MainActor @Sendable (WKNavigationResponsePolicy) -> Void
  ) {
    let response = navigationResponse.response
    guard let url = response.url, permits(url) else {
      if !verified { fail() }
      decisionHandler(.cancel)
      return
    }
    if !verified, navigationResponse.isForMainFrame,
      url != probe?.url || (response as? HTTPURLResponse)?.statusCode != 200
        || response.mimeType != "application/json"
    {
      fail()
      decisionHandler(.cancel)
      return
    }
    let disposition = (response as? HTTPURLResponse)?.value(
      forHTTPHeaderField: "Content-Disposition")
    if verified, navigationResponse.isForMainFrame,
      !navigationResponse.canShowMIMEType
        || disposition?.lowercased().hasPrefix("attachment") == true
    {
      decisionHandler(.download)
      return
    }
    decisionHandler(.allow)
  }

  func webView(
    _ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload
  ) {
    download.delegate = self
  }

  func webView(
    _ webView: WKWebView, navigationResponse: WKNavigationResponse,
    didBecome download: WKDownload
  ) {
    download.delegate = self
  }

  func download(
    _ download: WKDownload, decideDestinationUsing response: URLResponse,
    suggestedFilename: String,
    completionHandler: @escaping @MainActor @Sendable (URL?) -> Void
  ) {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(
      UUID().uuidString, isDirectory: true)
    let name = (suggestedFilename as NSString).lastPathComponent
    guard
      (try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true))
        != nil
    else {
      completionHandler(nil)
      return
    }
    let file = folder.appendingPathComponent(name.isEmpty ? "download" : name)
    downloads[ObjectIdentifier(download)] = file
    completionHandler(file)
  }

  func download(
    _ download: WKDownload, didReceive challenge: URLAuthenticationChallenge,
    completionHandler:
      @escaping @MainActor @Sendable (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
  ) {
    let answer = clientCertificate(for: challenge)
    completionHandler(answer.0, answer.1)
  }

  func downloadDidFinish(_ download: WKDownload) {
    guard let file = downloads.removeValue(forKey: ObjectIdentifier(download)),
      let webView = download.webView, let top = topController(webView)
    else { return }
    // iOS has no download folder for the app. The share sheet saves the file or opens it in an app.
    let sheet = UIActivityViewController(activityItems: [file], applicationActivities: nil)
    sheet.popoverPresentationController?.sourceView = webView
    sheet.popoverPresentationController?.sourceRect = CGRect(
      x: webView.bounds.midX, y: webView.bounds.midY, width: 0, height: 0)
    top.present(sheet, animated: true)
  }

  func download(_ download: WKDownload, didFailWithError error: any Error, resumeData: Data?) {
    downloads[ObjectIdentifier(download)] = nil
  }

  func webView(
    _ webView: WKWebView, didReceive challenge: URLAuthenticationChallenge,
    completionHandler:
      @escaping @MainActor @Sendable (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
  ) {
    let answer = clientCertificate(for: challenge)
    completionHandler(answer.0, answer.1)
  }

  private func clientCertificate(for challenge: URLAuthenticationChallenge) -> (
    URLSession.AuthChallengeDisposition, URLCredential?
  ) {
    let space = challenge.protectionSpace
    guard space.authenticationMethod == NSURLAuthenticationMethodClientCertificate else {
      return (.performDefaultHandling, nil)
    }

    let hostAllowed = isDeploymentUrl(
      origin: deployment.origin, url: "https://\(space.host):\(space.port)")
    guard !closed, space.protocol == "https", hostAllowed,
      !space.isProxy(), challenge.previousFailureCount == 0,
      space.distinguishedNames?.isEmpty != false
        || space.distinguishedNames?.contains(where: identity.issuerNames.contains) == true
    else {
      return (.rejectProtectionSpace, nil)
    }
    if let tag = identity.tokenTag, !PIVAccess.allow(tag) {
      return (.cancelAuthenticationChallenge, nil)
    }
    let intermediates = Array(identity.certificates.dropFirst())
    return (
      .useCredential,
      URLCredential(
        identity: identity.identity, certificates: intermediates.isEmpty ? nil : intermediates,
        persistence: identity.tokenTag == nil ? .forSession : .none
      )
    )
  }

  func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
    guard !closed, verified, !entryCommitted, webView.url != probe?.url,
      let url = webView.url, permits(url)
    else { return }
    entryCommitted = true
    view.alpha = 1
    view.accessibilityElementsHidden = false
    // A screen reader must not read the bundle page under this view.
    view.accessibilityViewIsModal = true
    onReady()
  }

  func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
    guard !closed, !verified, let probe, webView.url == probe.url else { return }
    webView.evaluateJavaScript("document.body?.innerText.slice(0, 4097)") { result, error in
      guard !self.closed, error == nil, webView.url == probe.url, let text = result as? String,
        confirmProbe(expect: probe.expect, body: Data(text.utf8))
      else {
        self.fail()
        return
      }
      self.verified = true
      webView.load(URLRequest(url: self.entry))
    }
  }

  // After the identity check, a failed load leaves the current page. The user can try again.
  func webView(
    _ webView: WKWebView, didFail navigation: WKNavigation!, withError error: any Error
  ) {
    if !verified { fail() }
  }

  func webView(
    _ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
    withError error: any Error
  ) {
    if !verified, (error as? URLError)?.code != .cancelled { fail() }
  }

  // Without this, the page stays blank when its process stops. Return to the deployment list,
  // or close the window that stopped.
  func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
    if webView !== self.webView {
      close(webView)
    } else if !closed {
      openDeployments()
    }
  }

  // A new-window link and window.open() come here. Deployment pages open in a window of this
  // browser. WebKit blocks window.open() without a tap, because
  // javaScriptCanOpenWindowsAutomatically is false.
  func webView(
    _ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
    for action: WKNavigationAction, windowFeatures: WKWindowFeatures
  ) -> WKWebView? {
    guard !closed, verified, let url = action.request.url, signIn == nil else { return nil }
    if permits(url) {
      return open(configuration)
    }
    if let scheme = url.scheme?.lowercased(), !localSchemes.contains(scheme) {
      UIApplication.shared.open(url)
    }
    return nil
  }

  func webViewDidClose(_ webView: WKWebView) {
    close(webView)
  }

  /// Make a window with the configuration that WebKit gives, and show it.
  private func open(_ configuration: WKWebViewConfiguration) -> WKWebView {
    let window = WKWebView(frame: .zero, configuration: configuration)
    window.navigationDelegate = self
    window.uiDelegate = self
    window.allowsLinkPreview = false
    window.translatesAutoresizingMaskIntoConstraints = false
    pages.addSubview(window)
    pin(window)
    let title = tabButton("\u{2026}") { [weak self, weak window] in
      if let window { self?.show(window) }
    }
    var close = UIButton.Configuration.plain()
    close.image = UIImage(systemName: "xmark")
    close.baseForegroundColor = .label
    let closeButton = UIButton(
      configuration: close,
      primaryAction: UIAction { [weak self, weak window] _ in
        if let window { self?.close(window) }
      })
    // shortcut: English only, as the other labels of this browser. Take the label from the web UI when the windows leave the prototype stage.
    closeButton.accessibilityLabel = "Close the window"
    let tab = UIStackView(arrangedSubviews: [title, closeButton])
    tabs.addArrangedSubview(tab)
    let observer = window.observe(\.title, options: [.new]) { [weak self, weak title] view, _ in
      guard let text = view.title, !text.isEmpty else { return }
      MainActor.assumeIsolated {
        title?.configuration?.title = text
        // A new title changes the tab widths.
        self?.reveal()
      }
    }
    windows.append(Window(view: window, tab: tab, title: title, observer: observer))
    show(window)
    return window
  }

  /// Close a window that a page opened. The main window stays.
  private func close(_ view: WKWebView) {
    guard let index = windows.firstIndex(where: { $0.view === view }) else { return }
    let window = windows.remove(at: index)
    window.observer.invalidate()
    window.tab.removeFromSuperview()
    view.stopLoading()
    view.navigationDelegate = nil
    view.uiDelegate = nil
    view.removeFromSuperview()
    show(current === view ? webView : current)
  }

  /// Show one window. The others keep running behind it.
  private func show(_ view: WKWebView) {
    current = view
    for page in pages.subviews { page.isHidden = page !== view }
    mark(mainTab, view === webView)
    for window in windows { mark(window.title, window.view === view) }
    tabArea.isHidden = windows.isEmpty
    reveal()
  }

  /// Scroll the tab of the shown window into view.
  private func reveal() {
    view.layoutIfNeeded()
    let tab = windows.first { $0.view === current }?.tab ?? mainTab
    tabScroll.scrollRectToVisible(tab.convert(tab.bounds, to: tabScroll), animated: true)
    fadeTabEdges()
  }

  func scrollViewDidScroll(_ scrollView: UIScrollView) { fadeTabEdges() }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    fadeTabEdges()
  }

  /// Fade an edge of the tabs when more tabs are out of view on that side.
  private func fadeTabEdges() {
    let bounds = tabScroll.bounds
    guard bounds.width > 0 else { return }
    let before = bounds.minX > 1
    let after = bounds.maxX < tabScroll.contentSize.width - 1
    let edge = min(32 / bounds.width, 0.5)
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    // The mask is in the coordinates of the scroll view, which move with the scroll offset.
    tabFade.frame = bounds
    tabFade.colors = [before ? UIColor.clear : .black, .black, .black, after ? .clear : .black]
      .map(\.cgColor)
    tabFade.locations = [0, edge, 1 - edge, 1].map { NSNumber(value: Double($0)) }
    CATransaction.commit()
  }

  private func pin(_ page: UIView) {
    NSLayoutConstraint.activate([
      page.topAnchor.constraint(equalTo: pages.topAnchor),
      page.bottomAnchor.constraint(equalTo: pages.bottomAnchor),
      page.leadingAnchor.constraint(equalTo: pages.leadingAnchor),
      page.trailingAnchor.constraint(equalTo: pages.trailingAnchor),
    ])
  }

  private func tabButton(_ title: String, select: @escaping () -> Void) -> UIButton {
    var tab = UIButton.Configuration.plain()
    tab.title = title
    tab.baseForegroundColor = .label
    tab.titleLineBreakMode = .byTruncatingTail
    tab.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer {
      var attributes = $0
      attributes.font = .systemFont(ofSize: 13)
      return attributes
    }
    let button = UIButton(configuration: tab, primaryAction: UIAction { _ in select() })
    button.widthAnchor.constraint(lessThanOrEqualToConstant: 160).isActive = true
    return button
  }

  /// The selected tab has the deployment colour behind it.
  private func mark(_ tab: UIButton, _ selected: Bool) {
    tab.isSelected = selected
    tab.configuration?.background.backgroundColor =
      selected ? deployment.uiColor.withAlphaComponent(0.4) : .clear
    tab.alpha = selected ? 1 : 0.7
    tab.accessibilityTraits = selected ? [.button, .selected] : .button
  }

  // Pages such as the TAK Server banner need alert(), confirm() and prompt(). Without these, WebKit cancels them.
  func webView(
    _ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
    initiatedByFrame frame: WKFrameInfo,
    completionHandler: @escaping @MainActor @Sendable () -> Void
  ) {
    panel(webView, message, cancel: false) { _ in completionHandler() }
  }

  func webView(
    _ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
    initiatedByFrame frame: WKFrameInfo,
    completionHandler: @escaping @MainActor @Sendable (Bool) -> Void
  ) {
    panel(webView, message, cancel: true, done: completionHandler)
  }

  func webView(
    _ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String,
    defaultText: String?, initiatedByFrame frame: WKFrameInfo,
    completionHandler: @escaping @MainActor @Sendable (String?) -> Void
  ) {
    guard let top = topController(webView) else { return completionHandler(nil) }
    let alert = UIAlertController(title: nil, message: prompt, preferredStyle: .alert)
    alert.addTextField { $0.text = defaultText }
    alert.addAction(
      UIAlertAction(title: "Cancel", style: .cancel) { _ in completionHandler(nil) })
    alert.addAction(
      UIAlertAction(title: "OK", style: .default) { _ in
        completionHandler(alert.textFields?.first?.text ?? "")
      })
    top.present(alert, animated: true)
  }

  private func panel(
    _ webView: WKWebView, _ message: String, cancel: Bool, done: @escaping (Bool) -> Void
  ) {
    guard let top = topController(webView) else { return done(false) }
    let alert = UIAlertController(title: nil, message: message, preferredStyle: .alert)
    if cancel {
      alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in done(false) })
    }
    alert.addAction(UIAlertAction(title: "OK", style: .default) { _ in done(true) })
    top.present(alert, animated: true)
  }

  private func topController(_ webView: WKWebView) -> UIViewController? {
    var top = webView.window?.rootViewController
    while let next = top?.presentedViewController { top = next }
    return top
  }

  private func fail() {
    if closed { return }
    closed = true
    onFailure()
  }

  /// The approval page scans a QR code. iOS asks the user. Other sites get no camera.
  func webView(
    _ webView: WKWebView,
    requestMediaCapturePermissionFor origin: WKSecurityOrigin,
    initiatedByFrame frame: WKFrameInfo,
    type: WKMediaCaptureType,
    decisionHandler: @escaping (WKPermissionDecision) -> Void
  ) {
    let url = "\(origin.protocol)://\(origin.host)\(origin.port == 0 ? "" : ":\(origin.port)")/"
    let allowed = type == .camera && isDeploymentUrl(origin: deployment.origin, url: url)
    decisionHandler(allowed ? .prompt : .deny)
  }

  private func permits(_ url: URL) -> Bool {
    isDeploymentUrl(origin: deployment.origin, url: url.absoluteString)
  }
}

/// Delete the website data of a deployment. Call it with no open browser for that deployment.
@MainActor
func clearDeploymentData(_ id: String) async {
  guard let uuid = UUID(uuidString: id) else { return }
  // A store that a web view still holds cannot be deleted, but it can be emptied.
  let store = WKWebsiteDataStore(forIdentifier: uuid)
  await store.removeData(
    ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast)
  try? await WKWebsiteDataStore.remove(forIdentifier: uuid)
}

/// Whether dark text reads better than white text on the colour.
private func isLight(_ color: UIColor) -> Bool {
  var red: CGFloat = 0
  var green: CGFloat = 0
  var blue: CGFloat = 0
  color.getRed(&red, green: &green, blue: &blue, alpha: nil)
  let linear = [red, green, blue].map {
    $0 <= 0.04045 ? $0 / 12.92 : pow(($0 + 0.055) / 1.055, 2.4)
  }
  return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2] > 0.179
}
