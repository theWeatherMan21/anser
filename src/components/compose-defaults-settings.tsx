import { Check, RotateCcw } from "lucide-react";
import { t } from "@/lib/i18n";
import { BODY_FONTS } from "@/lib/rich-body";
import type { ComposeStyleDefaults } from "@/lib/compose-presentation";
import { Button } from "./ui/button";
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "./ui/card";
import { Label } from "./ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "./ui/select";
import { ToggleGroup, ToggleGroupItem } from "./ui/toggle-group";

export interface ReadingComposeDefaults extends ComposeStyleDefaults {
  previewLines: number;
}

const DEFAULT_SIZES = [10, 11, 12, 13, 14, 16, 18, 20, 22, 24];

const COLOR_OPTIONS = [
  { label: "compose.toolbar.black", value: "#1d1d1f" },
  { label: "compose.toolbar.colorDarkGrey", value: "#48484a" },
  { label: "compose.toolbar.grey", value: "#6e6e73" },
  { label: "compose.toolbar.colorNavy", value: "#1e3a8a" },
  { label: "compose.toolbar.blue", value: "#007aff" },
  { label: "compose.toolbar.colorTeal", value: "#0d9488" },
  { label: "compose.toolbar.green", value: "#1e7b34" },
  { label: "compose.toolbar.colorDarkRed", value: "#9b1c1c" },
  { label: "compose.toolbar.colorBrown", value: "#8b5e3c" },
] as const;

export const SYSTEM_COMPOSE_DEFAULTS: ReadingComposeDefaults = {
  previewLines: 4,
  fontFamily: "",
  fontSize: 14,
  textColor: "",
  lineHeight: "1.65",
};

export function ComposeDefaultsSettings({
  value,
  ready,
  saving,
  onChange,
}: {
  value: ReadingComposeDefaults;
  ready: boolean;
  saving: boolean;
  onChange: (next: ReadingComposeDefaults) => void;
}) {
  const disabled = !ready || saving;
  const activeFont = value.fontFamily || "default";
  const activeSize = String(value.fontSize || 14);
  const activeLineHeight = value.lineHeight || "1.65";

  return (
    <Card className="compose-defaults-card">
      <CardHeader>
        <CardTitle>{t("compose.defaults.title")}</CardTitle>
        <CardDescription>{t("compose.defaults.description")}</CardDescription>
        <CardAction>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={disabled}
            onClick={() => onChange({ ...SYSTEM_COMPOSE_DEFAULTS })}
          >
            <RotateCcw className="size-3.5" />
            {t("compose.defaults.reset")}
          </Button>
        </CardAction>
      </CardHeader>
      <CardContent className="flex flex-col gap-5">
        {/* List preview lines */}
        <div className="compose-defaults-row">
          <Label>{t("compose.defaults.previewLines")}</Label>
          <ToggleGroup
            type="single"
            variant="outline"
            size="sm"
            aria-label={t("compose.defaults.previewLines")}
            value={String(value.previewLines)}
            disabled={disabled}
            onValueChange={(next) => {
              if (!next) return;
              onChange({ ...value, previewLines: Number(next) });
            }}
          >
            {[0, 1, 2, 3, 4, 5].map((lines) => (
              <ToggleGroupItem key={lines} value={String(lines)}>
                {lines === 0
                  ? t("compose.defaults.previewOff")
                  : t("compose.defaults.previewLinesUnit", { value0: lines })}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </div>

        {/* Default compose font family & size */}
        <div className="compose-defaults-grid">
          <div className="flex flex-col gap-2">
            <Label htmlFor="default-compose-font">
              {t("compose.defaults.fontFamily")}
            </Label>
            <Select
              value={activeFont}
              disabled={disabled}
              onValueChange={(font) =>
                onChange({
                  ...value,
                  fontFamily: font === "default" ? "" : font,
                })
              }
            >
              <SelectTrigger
                id="default-compose-font"
                aria-label={t("compose.defaults.fontFamily")}
                className="w-full"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent className="max-h-72">
                <SelectGroup>
                  <SelectItem value="default">
                    {t("compose.toolbar.defaultFont")} (Helvetica Neue)
                  </SelectItem>
                  {BODY_FONTS.map((font) => (
                    <SelectItem
                      key={font.value}
                      value={font.value}
                      style={{ fontFamily: font.value }}
                    >
                      {t(font.label)}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </div>

          <div className="flex flex-col gap-2">
            <Label htmlFor="default-compose-size">
              {t("compose.defaults.fontSize")}
            </Label>
            <Select
              value={activeSize}
              disabled={disabled}
              onValueChange={(size) =>
                onChange({ ...value, fontSize: Number(size) })
              }
            >
              <SelectTrigger
                id="default-compose-size"
                aria-label={t("compose.defaults.fontSize")}
                className="w-full tabular-nums"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  {DEFAULT_SIZES.map((size) => (
                    <SelectItem
                      key={size}
                      value={String(size)}
                      className="tabular-nums"
                    >
                      {size} pt
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </div>
        </div>

        {/* Line height */}
        <div className="compose-defaults-row">
          <Label>{t("compose.defaults.lineHeight")}</Label>
          <ToggleGroup
            type="single"
            variant="outline"
            size="sm"
            aria-label={t("compose.defaults.lineHeight")}
            value={activeLineHeight}
            disabled={disabled}
            onValueChange={(next) => {
              if (!next) return;
              onChange({ ...value, lineHeight: next });
            }}
          >
            <ToggleGroupItem value="1.4">
              {t("compose.defaults.lineHeightCompact")} (1.4)
            </ToggleGroupItem>
            <ToggleGroupItem value="1.65">
              {t("compose.defaults.lineHeightNormal")} (1.65)
            </ToggleGroupItem>
            <ToggleGroupItem value="1.85">
              {t("compose.defaults.lineHeightRelaxed")} (1.85)
            </ToggleGroupItem>
          </ToggleGroup>
        </div>

        {/* Default text color */}
        <div className="compose-defaults-row">
          <Label>{t("compose.defaults.textColor")}</Label>
          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              type="button"
              variant={!value.textColor ? "secondary" : "outline"}
              size="sm"
              className="h-7 px-2.5 text-xs"
              disabled={disabled}
              onClick={() => onChange({ ...value, textColor: "" })}
            >
              {t("compose.defaults.autoColor")}
            </Button>
            {COLOR_OPTIONS.map((color) => {
              const selected =
                (value.textColor || "").toLowerCase() ===
                color.value.toLowerCase();
              return (
                <Button
                  key={color.value}
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  className={`format-color-swatch ${selected ? "is-selected" : ""}`}
                  style={{ backgroundColor: color.value }}
                  aria-label={t(color.label)}
                  aria-pressed={selected}
                  disabled={disabled}
                  onClick={() => onChange({ ...value, textColor: color.value })}
                >
                  {selected && <Check className="size-3 text-white" />}
                </Button>
              );
            })}
          </div>
        </div>

        {/* Live preview */}
        <div className="flex flex-col gap-1.5">
          <Label>{t("compose.defaults.preview")}</Label>
          <div
            className="compose-defaults-preview"
            style={{
              fontFamily:
                value.fontFamily ||
                "'Helvetica Neue', -apple-system, BlinkMacSystemFont, 'PingFang SC', sans-serif",
              fontSize: `${value.fontSize || 14}pt`,
              lineHeight: activeLineHeight,
              color: value.textColor || undefined,
            }}
          >
            {t("compose.defaults.sample")}
          </div>
        </div>
      </CardContent>
    </Card>
  );
}
