import React from "react";
import { FileText, Layers, Settings } from "lucide-react";

export type AppTab = "viewer" | "convert" | "settings";

interface FloatingNavProps {
  active: AppTab;
  onChange: (tab: AppTab) => void;
  convertBadgeCount?: number;
}

/** Bottom bar that switches between viewer, converter and settings. */
export const FloatingNav: React.FC<FloatingNavProps> = ({
  active,
  onChange,
  convertBadgeCount = 0,
}) => {
  const items: { id: AppTab; label: string; icon: React.ElementType }[] = [
    { id: "viewer", label: "Viewer", icon: FileText },
    { id: "convert", label: "Converti", icon: Layers },
    { id: "settings", label: "Impostazioni", icon: Settings },
  ];

  return (
    <div className="floating-nav-wrap">
      <nav className="floating-nav" aria-label="Navigazione principale">
        {items.map((item) => {
          const Icon = item.icon;
          const isActive = active === item.id;
          return (
            <button
              key={item.id}
              type="button"
              className={`nav-item${isActive ? " active" : ""}`}
              onClick={() => onChange(item.id)}
              aria-current={isActive ? "page" : undefined}
            >
              <div style={{ position: "relative", display: "grid", placeItems: "center" }}>
                <Icon size={20} strokeWidth={isActive ? 2.1 : 1.75} />
                {item.id === "convert" && convertBadgeCount > 0 && (
                  <span
                    className="tabular"
                    style={{
                      position: "absolute",
                      top: -5,
                      right: -12,
                      minWidth: 16,
                      height: 16,
                      padding: "0 4px",
                      borderRadius: 999,
                      background: "var(--accent)",
                      color: "var(--on-accent)",
                      fontSize: 9.5,
                      fontWeight: 700,
                      display: "grid",
                      placeItems: "center",
                    }}
                  >
                    {convertBadgeCount}
                  </span>
                )}
              </div>
              <span className="nav-label">{item.label}</span>
            </button>
          );
        })}
      </nav>
    </div>
  );
};
