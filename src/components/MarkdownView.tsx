import React, { useMemo } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { ExternalLink } from "lucide-react";
import { cn } from "@/lib/cn";

const REMARK_PLUGINS = [remarkGfm];

/**
 * Safe GitHub-Flavored Markdown renderer powered by `react-markdown` + `remark-gfm`.
 * Raw HTML is disabled by default; only `https://` links are permitted and routed through
 * `onOpenUrl` (Tauri system browser handoff) instead of in-webview navigation.
 */

function formatBareUrlLabel(url: string): string {
  const prMatch = url.match(/^https:\/\/github\.com\/[^/]+\/[^/]+\/pull\/(\d+)$/i);
  if (prMatch) return `#${prMatch[1]}`;
  const issueMatch = url.match(/^https:\/\/github\.com\/[^/]+\/[^/]+\/issues\/(\d+)$/i);
  if (issueMatch) return `#${issueMatch[1]}`;
  const cmpMatch = url.match(/^https:\/\/github\.com\/[^/]+\/[^/]+\/compare\/(.+)$/i);
  if (cmpMatch) return cmpMatch[1];
  try {
    const parsed = new URL(url);
    const trimmedPath = parsed.pathname.replace(/\/$/, "");
    return trimmedPath ? `${parsed.host}${trimmedPath}` : parsed.host;
  } catch {
    return url;
  }
}

function allowHttpsOnly(url: string): string {
  return /^https:\/\//i.test(url.trim()) ? url.trim() : "";
}

function extractSingleText(children: React.ReactNode): string | null {
  if (typeof children === "string") return children;
  if (Array.isArray(children) && children.length === 1 && typeof children[0] === "string") {
    return children[0];
  }
  return null;
}

export function MarkdownView({
  content,
  onOpenUrl,
  className,
}: {
  content: string;
  onOpenUrl: (url: string) => void;
  className?: string;
}) {
  const components = useMemo<Components>(
    () => ({
    h1: ({ children }) => (
      <h1 className="text-[14px] font-semibold tracking-[-0.01em] text-[var(--text-primary)]">
        {children}
      </h1>
    ),
    h2: ({ children }) => (
      <h2 className="pt-1 text-[13px] font-semibold tracking-[-0.01em] text-[var(--text-primary)]">
        {children}
      </h2>
    ),
    h3: ({ children }) => (
      <h3 className="pt-0.5 text-[12.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)]">
        {children}
      </h3>
    ),
    p: ({ children }) => <p className="text-[var(--text-secondary)]">{children}</p>,
    ul: ({ children }) => (
      <ul className="list-disc space-y-1.5 pl-4 marker:text-[var(--accent)]">{children}</ul>
    ),
    ol: ({ children }) => (
      <ol className="list-decimal space-y-1.5 pl-4 marker:text-[var(--text-muted)]">{children}</ol>
    ),
    li: ({ children }) => <li className="pl-0.5 text-[var(--text-primary)]/90">{children}</li>,
    strong: ({ children }) => (
      <strong className="font-semibold text-[var(--text-primary)]">{children}</strong>
    ),
    blockquote: ({ children }) => (
      <blockquote className="border-l-2 border-[var(--accent-border)] pl-3 text-[var(--text-muted)]">
        {children}
      </blockquote>
    ),
    hr: () => <hr className="border-[var(--border-hairline)]" />,
    pre: ({ children }) => (
      <pre className="overflow-x-auto rounded-lg border border-[var(--border-hairline)] bg-[var(--surface-card)] p-2.5 text-[11px] text-[var(--text-primary)]">
        {children}
      </pre>
    ),
    code: ({ className: codeClass, children }) => {
      const isBlock = Boolean(codeClass && codeClass.startsWith("language-"));
      return isBlock ? (
        <code className={cn("font-mono-code text-[11px]", codeClass)}>{children}</code>
      ) : (
        <code className="font-mono-code rounded border border-[var(--border-hairline)] bg-[var(--surface-card)] px-1.5 py-0.5 text-[11px] text-[var(--text-primary)]">
          {children}
        </code>
      );
    },
    a: ({ href, children }) => {
      const safeHref = href ? allowHttpsOnly(href) : "";
      if (!safeHref) return <span>{children}</span>;
      const text = extractSingleText(children);
      const label = text && text.trim() === safeHref ? formatBareUrlLabel(safeHref) : children;
      return (
        <button
          type="button"
          title={safeHref}
          onClick={() => onOpenUrl(safeHref)}
          className="inline-flex items-center gap-0.5 font-medium text-[var(--accent)] underline decoration-[var(--accent-border)] underline-offset-2 transition-colors hover:opacity-80 cursor-pointer"
        >
          <span>{label}</span>
          <ExternalLink className="inline h-3 w-3 shrink-0" />
        </button>
      );
    },
    table: ({ children }) => (
      <div className="overflow-x-auto">
        <table className="w-full border-collapse text-left text-[11.5px]">{children}</table>
      </div>
    ),
    th: ({ children }) => (
      <th className="border-b border-[var(--border-strong)] px-2 py-1 font-semibold text-[var(--text-primary)]">
        {children}
      </th>
    ),
    td: ({ children }) => (
      <td className="border-b border-[var(--border-hairline)] px-2 py-1 text-[var(--text-secondary)]">
        {children}
      </td>
    ),
  }),
    [onOpenUrl]
  );

  return (
    <div
      className={cn(
        "space-y-2.5 text-xs leading-relaxed text-[var(--text-secondary)] select-text cursor-text",
        className
      )}
    >
      <ReactMarkdown
        remarkPlugins={REMARK_PLUGINS}
        urlTransform={allowHttpsOnly}
        components={components}
      >
        {content}
      </ReactMarkdown>
    </div>
  );
}
