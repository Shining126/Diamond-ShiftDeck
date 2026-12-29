import React from "react";
import appIcon from "../assets/app-icon-small.svg";

interface ShiftDeckLogoProps {
  size?: number;
}

/** The app icon, in the version without lettering that stays readable at small sizes. */
export const ShiftDeckLogo: React.FC<ShiftDeckLogoProps> = ({ size = 36 }) => (
  <img
    src={appIcon}
    width={size}
    height={size}
    alt="Diamond ShiftDeck"
    draggable={false}
    style={{ display: "block", flexShrink: 0 }}
  />
);
