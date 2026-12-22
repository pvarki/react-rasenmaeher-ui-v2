import { expect, test, vi } from "vitest";
import {
  loadRemote,
  registerRemotes,
} from "@module-federation/enhanced/runtime";
import { RemoteComponentFallback } from "./RemoteComponentFallback";
import { loadRemoteComponent } from "./remoteComponentLoader";

vi.mock("@module-federation/enhanced/runtime", () => ({
  registerRemotes: vi.fn(),
  loadRemote: vi.fn(),
}));
vi.mock("@/config/i18n", () => ({ default: {} }));

test("load a remote component or show the fallback", async () => {
  const load = () => loadRemoteComponent("demo", "/ui/demo/remoteEntry.js");
  const remote = { default: () => null };
  vi.mocked(loadRemote).mockResolvedValueOnce(remote);
  expect(await load()).toBe(remote);

  vi.mocked(loadRemote).mockResolvedValueOnce(null);
  expect((await load()).default).toBe(RemoteComponentFallback);
  expect(loadRemote).toHaveBeenCalledWith("demo-integration/remote-ui");

  vi.mocked(registerRemotes).mockImplementationOnce(() => {
    throw new Error("Registration failed");
  });
  expect((await load()).default).toBe(RemoteComponentFallback);
});
