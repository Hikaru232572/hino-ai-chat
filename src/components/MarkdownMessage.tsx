import { memo, useState } from "react";
import ReactMarkdown from "react-markdown";
import rehypeHighlight from "rehype-highlight";
import { Check, Copy } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { desktop } from "../bridge";

function CodeBlock({
  children,
  ...props
}: React.HTMLAttributes<HTMLPreElement>) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="code-block">
      <button
        className="code-copy"
        title="复制代码"
        onClick={async (e) => {
          const code =
            e.currentTarget.parentElement?.querySelector("code")?.textContent ??
            "";
          try {
            await navigator.clipboard.writeText(code);
            setCopied(true);
            setTimeout(() => setCopied(false), 1600);
          } catch {
            setCopied(false);
          }
        }}
      >
        {copied ? <Check size={14} /> : <Copy size={14} />}
        <span>{copied ? "已复制" : "复制代码"}</span>
      </button>
      <pre {...props}>{children}</pre>
    </div>
  );
}
export default memo(function MarkdownMessage({
  text,
  streaming,
}: {
  text: string;
  streaming: boolean;
}) {
  return (
    <div className="markdown">
      <ReactMarkdown
        skipHtml
        rehypePlugins={streaming ? [] : [rehypeHighlight]}
        components={{
          pre: CodeBlock,
          img: () => null,
          a: ({ href, children }) => (
            <a
              href={href}
              onClick={(e) => {
                e.preventDefault();
                if (href && /^https?:\/\//i.test(href)) {
                  if (desktop) void openUrl(href);
                  else window.open(href, "_blank", "noopener,noreferrer");
                }
              }}
            >
              {children}
            </a>
          ),
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
});
