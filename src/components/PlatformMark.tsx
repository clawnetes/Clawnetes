import { getPlatform } from "../core/platforms";
import type { AgentPlatform } from "../core/types";

interface PlatformMarkProps {
  platform: AgentPlatform;
  size?: number;
  resolvedTheme?: "light" | "dark";
}

export default function PlatformMark({ platform, size = 20, resolvedTheme = "dark" }: PlatformMarkProps) {
  const info = getPlatform(platform);
  const src = resolvedTheme === "light" && info.lightLogo ? info.lightLogo : info.logo;

  return (
    <img
      src={src}
      alt={info.name}
      width={size}
      height={size}
      className="shrink-0 rounded-md object-contain"
      style={{ width: size, height: size }}
    />
  );
}
