import React from "react";
import type { MeasureLevel, VariableType } from "../../types/ipc";

interface MeasureIconProps {
  measure: MeasureLevel;
  varType?: VariableType;
  size?: number;
  className?: string;
}

/**
 * Crisp SPSS-style measurement level glyph:
 * - Scale: yellow/amber diagonal ruler
 * - Ordinal: blue/green 3-step rising bars
 * - Nominal: red/blue/green 3 overlapping circles (with small 'a' badge for String)
 * - Unknown: muted question badge
 */
export const MeasureIcon: React.FC<MeasureIconProps> = ({
  measure,
  varType,
  size = 14,
  className = "",
}) => {
  const isString = varType?.kind === "string";

  if (measure === "scale") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 16 16"
        className={`shrink-0 ${className}`}
        aria-label="Scale"
      >
        <path
          d="M2.2 11.4 L11.4 2.2 L13.8 4.6 L4.6 13.8 Z"
          fill="#F59E0B"
          stroke="#92400E"
          strokeWidth="1"
          strokeLinejoin="round"
        />
        <line x1="6" y1="7.6" x2="7.2" y2="8.8" stroke="#78350F" strokeWidth="1" />
        <line x1="8" y1="5.6" x2="9.2" y2="6.8" stroke="#78350F" strokeWidth="1" />
        <line x1="10" y1="3.6" x2="11.2" y2="4.8" stroke="#78350F" strokeWidth="1" />
      </svg>
    );
  }

  if (measure === "ordinal") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 16 16"
        className={`shrink-0 ${className}`}
        aria-label="Ordinal"
      >
        <rect x="2" y="10" width="3.2" height="4" rx="0.5" fill="#10B981" />
        <rect x="6.4" y="6.5" width="3.2" height="7.5" rx="0.5" fill="#3B82F6" />
        <rect x="10.8" y="3" width="3.2" height="11" rx="0.5" fill="#EF4444" />
      </svg>
    );
  }

  if (measure === "nominal") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 16 16"
        className={`shrink-0 ${className}`}
        aria-label={isString ? "Nominal String" : "Nominal"}
      >
        <circle cx="5.2" cy="10.2" r="3.1" fill="#EF4444" />
        <circle cx="10.6" cy="10.2" r="3.1" fill="#22C55E" />
        <circle cx="7.9" cy="5.4" r="3.1" fill="#3B82F6" />
        {isString && (
          <text
            x="11.5"
            y="6.2"
            fontSize="6.5"
            fontWeight="700"
            fill="currentColor"
            className="select-none"
          >
            a
          </text>
        )}
      </svg>
    );
  }

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      className={`shrink-0 ${className}`}
      aria-label="Unknown"
    >
      <circle
        cx="8"
        cy="8"
        r="5.5"
        fill="none"
        stroke="#64748B"
        strokeWidth="1.2"
        strokeDasharray="2 1.5"
      />
      <text x="5.8" y="10.8" fontSize="8" fontWeight="700" fill="#64748B">
        ?
      </text>
    </svg>
  );
};
