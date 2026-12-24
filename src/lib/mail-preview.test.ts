import { describe, expect, it } from "vitest";
import {
  chooseBestPreview,
  isDirtyPreview,
  needsPreviewBackfill,
  previewFromBody,
  shouldReplacePreview,
} from "./mail-preview";

describe("mail-preview helpers", () => {
  it("flags short raw base64 and MIME boundaries without false-positives on English prose", () => {
    expect(isDirtyPreview("RGVhciBDbGllbnQNCg0")).toBe(true);
    expect(isDirtyPreview("--=_Part_697102_1392485532")).toBe(true);
    expect(isDirtyPreview("Content-Type: text/plain; charset=utf-8")).toBe(true);
    expect(isDirtyPreview("Dear=20Client=0D=0A")).toBe(true);

    expect(
      isDirtyPreview(
        "Dear Kivanc Shipper accept POL SHANGHAI, pls kindly check below option Carrier HPL COC SHANGHAI IZMIT ETD 01/01 ETA 05/02 OF USD 6900/40 HC",
      ),
    ).toBe(false);
    expect(
      isDirtyPreview(
        "--> Dear, POLSTAR HOLDING WOŁOSZCZUK SP. K. 帮忙问问这个抬头的EORI号哦",
      ),
    ).toBe(false);
    expect(
      isDirtyPreview("Tracking link: https://example.com/track?id=ab12"),
    ).toBe(false);
  });

  it("upgrades truncated or dirty previews from full body text", () => {
    expect(
      chooseBestPreview(
        "Dear Jared,",
        "Dear Jared,\n\nVGM保函请查收，我司货款未收齐，国外和我司做的见提单复印件付款。",
      ),
    ).toBe(
      "Dear Jared, VGM保函请查收，我司货款未收齐，国外和我司做的见提单复印件付款。",
    );
    expect(
      chooseBestPreview(
        "RGVhciBDbGllbnQNCg0",
        "Dear Client\n\nATD 25-Nov\nETA 29-Dec",
      ),
    ).toBe("Dear Client ATD 25-Nov ETA 29-Dec");
    expect(shouldReplacePreview("Dear Jared,", previewFromBody("Dear Jared, VGM保函请查收"))).toBe(true);
    expect(shouldReplacePreview("Dear Jared, VGM保函请查收，我司货款未收齐", "Dear Jared,")).toBe(false);
    expect(needsPreviewBackfill("Dear Jared,")).toBe(true);
    expect(needsPreviewBackfill("RGVhciBDbGllbnQNCg0")).toBe(true);
    expect(
      needsPreviewBackfill(
        "Dear Jared, VGM保函请查收，我司货款未收齐，国外和我司做的见提单复印件付款。",
      ),
    ).toBe(false);
  });
});
