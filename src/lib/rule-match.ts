import type { Mail, Rule } from "./types";
export type RuleMatchState = "match" | "noMatch" | "needsBody";
function extractHeaderEmailsLower(header: string): Set<string> {
  const out = new Set<string>();
  if (!header.trim()) return out;
  for (const match of header.matchAll(
    /[A-Za-z0-9.!#$%&'*+/=?^_`{|}~-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+/g,
  )) {
    out.add(match[0].toLowerCase());
  }
  return out;
}
export function ruleBodyAvailable(mail: Mail): boolean {
  return (
    mail.savedLocally !== false &&
    !mail.parseWarnings?.some(
      (w) =>
        w.startsWith("text/plain 正文片段无法解码：") ||
        w.startsWith("text/html 正文片段无法解码："),
    )
  );
}
export function ruleMatchState(
  rule: Rule,
  mail: Mail,
  bodyAvailable = ruleBodyAvailable(mail),
  contactGroups?: Record<string, string[]>,
): RuleMatchState {
  if (
    !rule.enabled ||
    !rule.conditions.length ||
    (rule.accountId && rule.accountId !== mail.accountId)
  )
    return "noMatch";
  let unknown = false;
  for (const condition of rule.conditions) {
    if (
      ((condition.field === "body" || condition.field === "sizeKb") &&
        !bodyAvailable) ||
      (["cc", "recipientsOrCc", "priority"].includes(condition.field) &&
        mail.headerMetadataKnown === false) ||
      (condition.field === "attachment" &&
        !bodyAvailable &&
        !mail.attachmentMetadataKnown &&
        !mail.hasAttachments)
    ) {
      unknown = true;
      continue;
    }
    let matched: boolean;
    if (
      condition.operator === "inGroup" ||
      condition.operator === "notInGroup"
    ) {
      const members = contactGroups?.[condition.value.trim()];
      if (!members || !members.length) {
        matched = false;
      } else {
        const lowerSet = new Set(members.map((m) => m.trim().toLowerCase()));
        const headerHit = (header: string) => {
          for (const email of extractHeaderEmailsLower(header)) {
            if (lowerSet.has(email)) return true;
          }
          return false;
        };
        let hit = false;
        if (condition.field === "sender") hit = headerHit(mail.sender ?? "");
        else if (condition.field === "recipients")
          hit = headerHit(mail.recipients ?? "");
        else if (condition.field === "cc") hit = headerHit(mail.cc ?? "");
        else if (condition.field === "recipientsOrCc")
          hit =
            headerHit(mail.recipients ?? "") || headerHit(mail.cc ?? "");
        matched = condition.operator === "inGroup" ? hit : !hit;
      }
    } else if (condition.field === "attachment")
      matched = mail.hasAttachments === (condition.value !== "false");
    else if (condition.field === "read" || condition.field === "starred")
      matched =
        (condition.field === "read" ? mail.isRead : mail.starred) ===
        (condition.value !== "false");
    else if (condition.field === "priority")
      matched =
        (["high", "low"].includes(mail.priority ?? "")
          ? mail.priority
          : "normal") === condition.value;
    else if (condition.field === "ageDays") {
      const days = Number(condition.value);
      const sent = Date.parse(mail.date);
      const age = Number.isFinite(sent)
        ? Math.floor((Date.now() - sent) / 86_400_000)
        : NaN;
      matched =
        Number.isSafeInteger(days) &&
        days >= 0 &&
        Number.isFinite(age) &&
        (condition.operator === "greaterThan"
          ? age > days
          : condition.operator === "lessThan"
            ? age < days
            : condition.operator === "equals" && age === days);
    } else if (condition.field === "recipientsOrCc") {
      const value = condition.value.toLowerCase();
      const hit = (text: string) => {
        const lower = text.toLowerCase();
        switch (condition.operator) {
          case "contains":
            return lower.includes(value);
          case "notContains":
            return !lower.includes(value);
          case "equals":
            return lower === value;
          case "startsWith":
            return lower.startsWith(value);
          case "endsWith":
            return lower.endsWith(value);
          default:
            return false;
        }
      };
      const to = hit(mail.recipients ?? "");
      const cc = hit(mail.cc ?? "");
      matched = condition.operator === "notContains" ? to && cc : to || cc;
    } else if (condition.field === "sizeKb") {
      const kb = Number(condition.value);
      const bytes = kb * 1024;
      matched =
        Number.isSafeInteger(bytes) &&
        bytes >= 0 &&
        (condition.operator === "greaterThan"
          ? mail.size > bytes
          : condition.operator === "lessThan"
            ? mail.size < bytes
            : condition.operator === "equals" && mail.size === bytes);
    } else {
      const values: Record<string, string> = {
        sender: mail.sender,
        recipients: mail.recipients,
        cc: mail.cc ?? "",
        subject: mail.subject,
        body: mail.body,
        date: mail.date,
      };
      const text = (values[condition.field] ?? "").toLowerCase(),
        value = condition.value.toLowerCase();
      switch (condition.operator) {
        case "contains":
          matched = text.includes(value);
          break;
        case "notContains":
          matched = !text.includes(value);
          break;
        case "equals":
          matched = text === value;
          break;
        case "startsWith":
          matched = text.startsWith(value);
          break;
        case "endsWith":
          matched = text.endsWith(value);
          break;
        case "before":
          matched = text.slice(0, 10) < value;
          break;
        case "after":
          matched = text.slice(0, 10) > value;
          break;
        default:
          matched = false;
      }
      if (!(condition.field in values)) matched = false;
    }
    if (rule.mode === "all" && !matched) return "noMatch";
    if (rule.mode === "any" && matched) return "match";
  }
  return unknown ? "needsBody" : rule.mode === "all" ? "match" : "noMatch";
}
export function ruleMatches(
  rule: Rule,
  mail: Mail,
  contactGroups?: Record<string, string[]>,
): boolean {
  return (
    ruleMatchState(rule, mail, ruleBodyAvailable(mail), contactGroups) ===
    "match"
  );
}
