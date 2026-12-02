import type { ButtonHTMLAttributes } from "react";

type Props = ButtonHTMLAttributes<HTMLButtonElement> & { tone?: "primary" | "danger" | "plain" };

/** A real <button>: keyboard, focus ring and disabled state come from the platform and the tokens. */
export function Button({ tone = "plain", className = "", type = "button", ...rest }: Props) {
  return <button type={type} className={`btn btn-${tone} ${className}`.trim()} {...rest} />;
}
