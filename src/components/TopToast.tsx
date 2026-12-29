import React from "react";
import { AlertCircle, CheckCircle2, Info } from "lucide-react";

export interface ToastMessage {
  id: number;
  text: string;
  tone: "info" | "positive" | "negative";
}

interface TopToastProps {
  toast: ToastMessage | null;
}

/** Short message shown at the top of the window. */
export const TopToast: React.FC<TopToastProps> = ({ toast }) => {
  if (!toast) return null;

  const Icon =
    toast.tone === "positive"
      ? CheckCircle2
      : toast.tone === "negative"
        ? AlertCircle
        : Info;

  const iconColor =
    toast.tone === "positive"
      ? "var(--positive)"
      : toast.tone === "negative"
        ? "var(--negative)"
        : "#F5F5F7";

  return (
    <div className="toast-banner" role="status" aria-live="polite">
      <Icon size={17} strokeWidth={1.75} style={{ color: iconColor, flexShrink: 0 }} />
      <span
        style={{
          display: "-webkit-box",
          WebkitLineClamp: 2,
          WebkitBoxOrient: "vertical",
          overflow: "hidden",
        }}
      >
        {toast.text}
      </span>
    </div>
  );
};
