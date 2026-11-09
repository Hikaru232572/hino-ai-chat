import { useEffect, useState } from "react";
import { UserRound } from "lucide-react";
import { loadAvatar } from "../avatar";
import hinoIcon from "../assets/hino-icon.png";
import type { Bot } from "../types";
export default function BotAvatar({
  bot,
  large = false,
}: {
  bot: Bot;
  large?: boolean;
}) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    setUrl(null);
    void loadAvatar(bot).then((v) => {
      if (live) setUrl(v);
    });
    return () => {
      live = false;
    };
  }, [bot.id, bot.updatedAt, bot.hasAvatar]);
  return (
    <span
      className={`bot-avatar ${large ? "large" : ""} ${bot.id === "hino" ? "hino-avatar" : ""}`}
      aria-hidden="true"
    >
      {url ? (
        <img src={url} alt="" onError={() => setUrl(null)} />
      ) : bot.id === "hino" ? (
        <img src={hinoIcon} alt="" />
      ) : (
        <UserRound size={large ? 28 : 16} />
      )}
    </span>
  );
}
