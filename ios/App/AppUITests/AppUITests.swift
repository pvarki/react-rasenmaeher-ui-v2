import XCTest

/// Runs the app against a deployment. The defaults are for the local test server.
/// Set `TEST_RUNNER_DEPLOYMENT_URL`, `TEST_RUNNER_INVITE_CODE` and `TEST_RUNNER_MTLS_URL`
/// in the environment of `xcodebuild` to use another deployment.
final class AppUITests: XCTestCase {
  private let env = ProcessInfo.processInfo.environment
  private lazy var deploymentURL = env["DEPLOYMENT_URL"] ?? "https://join.127.0.0.1.sslip.io:18443"
  private lazy var inviteCode = env["INVITE_CODE"] ?? "FIXTURE"
  private lazy var mtlsURL = env["MTLS_URL"] ?? "https://mtls.join.127.0.0.1.sslip.io:18443"
  // The test server accepts each callsign once, so each test makes a new one.
  private let callsign = newCallsign()
  private let second = newCallsign()
  private let app = XCUIApplication()
  private var web: XCUIElement { app.webViews.firstMatch }

  override func setUp() {
    continueAfterFailure = false
    // The app keeps its deployments between runs. Remove them through the app.
    removeAllDeployments()
    addTeardownBlock { self.removeAllDeployments() }
  }

  func testEnrollWithInvite() {
    enroll()
    XCTAssertTrue(row(callsign).exists)
    XCTAssertTrue(web.staticTexts.matching(labelPrefix("Key storage:")).firstMatch.exists)
  }

  func testOpenDeploymentAndReturn() {
    enroll()
    openButton(callsign).tap()
    let bar = browserBar(callsign)
    XCTAssertTrue(bar.waitForExistence(timeout: 20))
    XCTAssertTrue(authenticated(callsign).waitForExistence(timeout: 20))
    bar.tap()
    XCTAssertTrue(row(callsign).waitForExistence(timeout: 10))
  }

  func testTwoIdentitiesOnOneDeployment() {
    enrollTwo()
    XCTAssertTrue(row(callsign).exists)
    XCTAssertTrue(row(second).exists)
    XCTAssertEqual(web.buttons.matching(identifier: "Login with Certificate").count, 2)
    openButton(second).tap()
    let bar = browserBar(second)
    XCTAssertTrue(bar.waitForExistence(timeout: 20))
    bar.tap()
    XCTAssertTrue(row(second).waitForExistence(timeout: 10))
  }

  func testRemoveDeployment() {
    enroll()
    removeFirstDeployment()
    XCTAssertTrue(web.staticTexts["Join a deployment"].waitForExistence(timeout: 10))
  }

  func testSignInHandoffConfirmation() {
    enroll()
    openSignInLink()
    web.buttons["Sign in as \(callsign)"].tap()
    XCTAssertTrue(browserBar(callsign).waitForExistence(timeout: 20))
    XCTAssertTrue(authenticated(callsign).waitForExistence(timeout: 20))
  }

  func testSignInHandoffOffersEachIdentity() {
    enrollTwo()
    openSignInLink()
    XCTAssertTrue(web.buttons["Sign in as \(callsign)"].exists)
    web.buttons["Sign in as \(second)"].tap()
    XCTAssertTrue(browserBar(second).waitForExistence(timeout: 20))
    XCTAssertTrue(authenticated(second).waitForExistence(timeout: 20))
  }

  // MARK: Steps

  /// Enrolls two identities on the same deployment.
  private func enrollTwo() {
    enroll()
    web.buttons["Add a deployment"].tap()
    enroll(second)
  }

  /// Opens the sign-in link of the deployment and waits for the dialog.
  private func openSignInLink() {
    let redirect = "https://example.org/cb"
    let target =
      "\(mtlsURL)/?redirect_uri=" + redirect.addingPercentEncoding(
        withAllowedCharacters: .alphanumerics)!
    let link =
      "odenroll://auth?url=" + target.addingPercentEncoding(withAllowedCharacters: .alphanumerics)!
    XCUIDevice.shared.system.open(URL(string: link)!)
    // iOS may ask to open the link in the app.
    let prompt = XCUIApplication(bundleIdentifier: "com.apple.springboard").alerts.buttons["Open"]
    if prompt.waitForExistence(timeout: 3) { prompt.tap() }
    XCTAssertTrue(web.staticTexts["Sign in with your certificate?"].waitForExistence(timeout: 20))
  }

  /// The list row title of an identity: `<deployment name> · <callsign>`.
  private func row(_ name: String) -> XCUIElement {
    web.staticTexts.matching(labelContains(" · \(name)")).firstMatch
  }

  /// The "Login with Certificate" button under the row title of an identity.
  private func openButton(_ name: String) -> XCUIElement {
    let top = row(name).frame.maxY
    let below = web.buttons.matching(identifier: "Login with Certificate").allElementsBoundByIndex
      .filter { $0.frame.minY > top }
    return below.min { $0.frame.minY < $1.frame.minY }!
  }

  private func browserBar(_ name: String) -> XCUIElement {
    app.buttons.matching(labelPrefix("Deployments:")).matching(labelContains(name)).firstMatch
  }

  private func enroll() {
    enroll(callsign)
  }

  /// Joins with the invite link, sets the callsign and waits for the approval.
  private func enroll(_ callsign: String) {
    let deployment = web.textFields.element(boundBy: 0)
    XCTAssertTrue(deployment.waitForExistence(timeout: 20))
    deployment.tap()
    deployment.typeText("\(deploymentURL)/login?code=\(inviteCode)")
    // The app moves the code from the link to the code field.
    let code = web.textFields.element(boundBy: 1)
    waitFor { code.value as? String == self.inviteCode }
    hideKeyboard()
    web.buttons["Login with Code"].tap()
    XCTAssertTrue(web.staticTexts["Setup Your Callsign"].waitForExistence(timeout: 20))
    let field = web.textFields.firstMatch
    field.tap()
    field.typeText(callsign)
    hideKeyboard()
    web.buttons["Continue"].tap()
    // Without hardware key storage (as on a simulator), the app asks to use a software key.
    let softwareKey = web.buttons["Continue with a software key"]
    if softwareKey.waitForExistence(timeout: 5) { softwareKey.tap() }
    // The test server approves by itself. A real deployment needs an admin: print the code for the approver.
    if !row(callsign).waitForExistence(timeout: 8),
      web.buttons["Details"].exists
    {
      web.buttons["Details"].tap()
      // The code is the text after its label. The page may show the labels in capitals.
      let texts = web.staticTexts
      let label = texts.matching(NSPredicate(format: "label ==[c] 'Approval code'")).firstMatch
      if label.waitForExistence(timeout: 10) {
        let all = texts.allElementsBoundByIndex
        if let i = all.firstIndex(where: { $0.label.lowercased() == "approval code" }) {
          NSLog("E2E-APPROVAL \(callsign) \(all[i + 1].label)")
        }
      }
    }
    // The test server approves after a few status checks. The waiting room can pass too fast to see.
    XCTAssertTrue(row(callsign).waitForExistence(timeout: 90))
  }

  private func authenticated(_ callsign: String) -> XCUIElement {
    // A real deployment may cover its page with a guide sheet that hides the page from the tests.
    let skipGuide = app.buttons["Do not show me guides automatically"]
    if skipGuide.waitForExistence(timeout: 10) { skipGuide.tap() }
    // The test server says "Authenticated as <callsign>", a real deployment greets the callsign.
    // Look inside the browser, not at the list under it: the browser is the last web view.
    return app.webViews.allElementsBoundByIndex.last!.staticTexts.matching(labelContains(callsign))
      .firstMatch
  }

  private func removeAllDeployments() {
    app.terminate()
    app.launch()
    let remove = web.buttons["Remove the deployment"]
    while remove.waitForExistence(timeout: 5) {
      removeFirstDeployment()
    }
  }

  /// Taps the remove button of the first deployment, then the one in the dialog.
  private func removeFirstDeployment() {
    web.buttons["Remove the deployment"].firstMatch.tap()
    web.buttons.matching(identifier: "Remove the deployment").allElementsBoundByIndex.last!.tap()
  }

  /// On an iPhone the keyboard covers the buttons below the field.
  private func hideKeyboard() {
    let done = app.toolbars.buttons["Done"]
    if done.exists { done.tap() }
  }

  private func waitFor(_ condition: @escaping () -> Bool) {
    let done = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in condition() }, object: nil)
    wait(for: [done], timeout: 10)
  }

  private func labelPrefix(_ text: String) -> NSPredicate {
    NSPredicate(format: "label BEGINSWITH %@", text)
  }

  private func labelContains(_ text: String) -> NSPredicate {
    NSPredicate(format: "label CONTAINS %@", text)
  }
}

private func newCallsign() -> String {
  "ui" + UUID().uuidString.prefix(8).lowercased().filter { $0 != "-" }
}
