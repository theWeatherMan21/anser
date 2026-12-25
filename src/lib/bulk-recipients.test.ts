// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import {
  applyBulkGroupPlaceholders,
  bulkGroupsSignature,
  extractAddressesFromCell,
  mergeBulkGroupRecipients,
  parseBulkClipboard,
  parseHtmlTableGrid,
  parseTsvGrid,
} from "./bulk-recipients";

describe("extractAddressesFromCell", () => {
  it("handles semicolon, Chinese comma, newline, slash, and display names with deduplication", () => {
    const result = extractAddressesFromCell(
      'Alice <alice@example.com>; Bob@example.com， "Zhang, Wei" <wei@example.com>\nContact: carol@example.com / ALICE@example.com',
    );
    expect(result).toEqual([
      { name: "Alice", email: "alice@example.com" },
      { name: "", email: "Bob@example.com" },
      { name: "Zhang, Wei", email: "wei@example.com" },
      { name: "", email: "carol@example.com" },
    ]);
  });

  it("strips mailto: prefix and returns empty array for non-email text", () => {
    expect(extractAddressesFromCell("mailto:ops@example.com")).toEqual([
      { name: "", email: "ops@example.com" },
    ]);
    expect(extractAddressesFromCell("No email here")).toEqual([]);
  });
});

describe("parseTsvGrid & parseHtmlTableGrid", () => {
  it("parses Excel RFC-4180 quoted multiline TSV cells", () => {
    const grid = parseTsvGrid(
      '"a@x.com\nb@x.com"\tc@y.com\r\n"d@z.com; ""quote"" <e@z.com>"\r\n',
    );
    expect(grid).toEqual([
      ["a@x.com\nb@x.com", "c@y.com"],
      ['d@z.com; "quote" <e@z.com>'],
    ]);
  });

  it("extracts table rows and preserves <br> breaks from Excel HTML clipboard", () => {
    const html =
      '<table><tr><td>a@one.com<br>b@one.com</td></tr><tr><td>c@two.com</td></tr></table>';
    expect(parseHtmlTableGrid(html)).toEqual([
      ["a@one.com\nb@one.com"],
      ["c@two.com"],
    ]);
    expect(parseHtmlTableGrid("<div>plain html</div>")).toBeNull();
  });
});

describe("parseBulkClipboard", () => {
  it("treats each cell in a single-column Excel HTML table as an independent group", () => {
    const parsed = parseBulkClipboard({
      html:
        "<table>" +
        "<tr><td>alice@a.com<br>ops@a.com</td></tr>" +
        "<tr><td>bob@b.com</td></tr>" +
        "<tr><td></td></tr>" +
        "</table>",
      text: '"alice@a.com\nops@a.com"\nbob@b.com',
    });
    expect(parsed.detectedLabelColumn).toBe(false);
    expect(parsed.groups).toHaveLength(2);
    expect(parsed.totalAddresses).toBe(3);
    expect(parsed.groups[0].name).toBe("");
    expect(parsed.groups[0].to).toBe("alice@a.com, ops@a.com");
    expect(parsed.groups[1].to).toBe("bob@b.com");
  });

  it("treats every email cell in a multi-column grid as its own group and counts skipped cells", () => {
    const parsed = parseBulkClipboard({
      text: "a@x.com\tb@x.com\nN/A\tc@x.com; d@x.com",
    });
    expect(parsed.detectedLabelColumn).toBe(false);
    expect(parsed.groups).toHaveLength(3);
    expect(parsed.totalAddresses).toBe(4);
    expect(parsed.skippedCells).toBe(1);
    expect(parsed.groups.map((g) => g.to)).toEqual([
      "a@x.com",
      "b@x.com",
      "c@x.com, d@x.com",
    ]);
  });

  it("auto-detects 2-column [Label | Emails] tables and skips a text-only header row", () => {
    const parsed = parseBulkClipboard({
      html:
        "<table>" +
        "<tr><th>Partner</th><th>Emails</th></tr>" +
        "<tr><td>Poland Agent</td><td>pl1@example.com<br>pl2@example.com</td></tr>" +
        "<tr><td>Turkey Agent</td><td>tr@example.com</td></tr>" +
        "</table>",
    });
    expect(parsed.detectedLabelColumn).toBe(true);
    expect(parsed.skippedCells).toBe(0);
    expect(parsed.groups).toHaveLength(2);
    expect(parsed.totalAddresses).toBe(3);
    expect(parsed.groups[0].name).toBe("Poland Agent");
    expect(parsed.groups[0].to).toBe("pl1@example.com, pl2@example.com");
    expect(parsed.groups[1].name).toBe("Turkey Agent");
    expect(parsed.groups[1].to).toBe("tr@example.com");
  });
});

describe("mergeBulkGroupRecipients & helpers", () => {
  it("deduplicates To, group Cc, and global Cc and strips Cc entries already in To", () => {
    const merged = mergeBulkGroupRecipients(
      {
        id: "g1",
        name: "Poland",
        to: "a@x.com, A@x.com",
        cc: "b@x.com, a@x.com",
      },
      "mgr@x.com, B@x.com",
    );
    expect(merged.invalidTo).toBe(false);
    expect(merged.invalidCc).toBe(false);
    expect(merged.toText).toBe("a@x.com");
    expect(merged.ccText).toBe("b@x.com, mgr@x.com");
  });

  it("flags invalid tokens in To or Cc", () => {
    const bad = mergeBulkGroupRecipients(
      { id: "g1", name: "", to: "not-an-email", cc: "" },
      "",
    );
    expect(bad.invalidTo).toBe(true);
    expect(bad.invalidCc).toBe(false);
  });

  it("replaces {{组名}} / {{group}} only when present", () => {
    expect(applyBulkGroupPlaceholders("Monthly Update", "Poland")).toBe(
      "Monthly Update",
    );
    expect(
      applyBulkGroupPlaceholders("Hello {{组名}} / {{GROUP}}", "Poland"),
    ).toBe("Hello Poland / Poland");
  });

  it("produces stable signatures for dirty tracking", () => {
    const groups = [{ id: "1", name: "A", to: "a@x.com", cc: "" }];
    expect(bulkGroupsSignature(groups, "acc1", "")).toBe(
      bulkGroupsSignature(groups, "acc1", "  "),
    );
    expect(bulkGroupsSignature(groups, "acc1", "")).not.toBe(
      bulkGroupsSignature(groups, "acc2", ""),
    );
  });
});
