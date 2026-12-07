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
  private let callsign = "ui" + UUID().uuidString.prefix(8).lowercased().filter { $0 != "-" }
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
    XCTAssertTrue(web.staticTexts["Callsign: \(callsign)"].exists)
    XCTAssertTrue(web.staticTexts.matching(labelPrefix("Key storage:")).firstMatch.exists)
  }

  func testOpenDeploymentAndReturn() {
    enroll()
    web.buttons["Login with Certificate"].tap()
    let bar = app.buttons.matching(labelPrefix("Deployments:")).firstMatch
    XCTAssertTrue(bar.waitForExistence(timeout: 20))
    XCTAssertTrue(authenticated().waitForExistence(timeout: 20))
    bar.tap()
    XCTAssertTrue(web.staticTexts["Callsign: \(callsign)"].waitForExistence(timeout: 10))
  }

  func testRemoveDeployment() {
    enroll()
    removeFirstDeployment()
    XCTAssertTrue(web.staticTexts["Join a deployment"].waitForExistence(timeout: 10))
  }

  func testSignInHandoffConfirmation() {
    enroll()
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
    let title = web.staticTexts["Sign in with your certificate?"]
    XCTAssertTrue(title.waitForExistence(timeout: 20))
    XCTAssertTrue(web.staticTexts.matching(labelContains(callsign)).firstMatch.exists)
    web.buttons["Sign in"].tap()
    XCTAssertTrue(authenticated().waitForExistence(timeout: 20))
  }

  // MARK: Steps

  /// Joins with the invite link, sets the callsign and waits for the approval.
  private func enroll() {
    let deployment = web.textFields.element(boundBy: 0)
    XCTAssertTrue(deployment.waitForExistence(timeout: 20))
    deployment.tap()
    deployment.typeText("\(deploymentURL)/login?code=\(inviteCode)")
    // The app moves the code from the link to the code field.
    let code = web.textFields.element(boundBy: 1)
    waitFor { code.value as? String == self.inviteCode }
    web.buttons["Login with Code"].tap()
    XCTAssertTrue(web.staticTexts["Setup Your Callsign"].waitForExistence(timeout: 20))
    let field = web.textFields.firstMatch
    field.tap()
    field.typeText(callsign)
    web.buttons["Continue"].tap()
    // The test server approves after a few status checks. The waiting room can pass too fast to see.
    XCTAssertTrue(web.staticTexts["Callsign: \(callsign)"].waitForExistence(timeout: 90))
  }

  private func authenticated() -> XCUIElement {
    app.staticTexts["Authenticated as \(callsign)"]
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
