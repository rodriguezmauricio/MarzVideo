import { describe, expect, it } from "vitest";
import { joinList, splitList } from "./NeverRecordRows";
import { DEFAULT_NEVER_RECORD, fakeSettingsApi } from "./settingsApi";

describe("never record list", () => {
  it("splits on commas, trims, drops empties and repeats in any case", () => {
    expect(splitList("1Password, WhatsApp , ,whatsapp,  sign in ")).toEqual(["1Password", "WhatsApp", "sign in"]);
    expect(splitList("  ")).toEqual([]);
    expect(joinList(["bank", "sign in"])).toBe("bank, sign in");
  });

  it("starts from the built-in list and saves changes (browser fake)", async () => {
    const api = fakeSettingsApi();
    expect(await api.neverRecord()).toEqual(DEFAULT_NEVER_RECORD);
    const saved = await api.setNeverRecord({ apps: [" KeePass ", "keepass"], words: ["bank"] });
    expect(saved).toEqual({ apps: ["KeePass"], words: ["bank"] });
    expect(await api.neverRecord()).toEqual(saved);
  });

  it("matches the engine's built-in list", () => {
    expect(DEFAULT_NEVER_RECORD.apps).toContain("1Password");
    expect(DEFAULT_NEVER_RECORD.apps).toContain("CredentialUIBroker");
    expect(DEFAULT_NEVER_RECORD.words).toContain("bank");
    expect(DEFAULT_NEVER_RECORD.words).toContain("sign in");
  });
});
