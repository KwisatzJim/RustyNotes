import { Component, createElement as h, memo, useState, type ReactNode } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import Markdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";

export const MAX_PREVIEW_CHARACTERS = 100_000;
type MarkdownNode = { type: string; value?: string; children?: MarkdownNode[]; data?: { hName: string } };

// Markdown has no standard underline syntax. RustyNotes uses ++text++ and turns
// it into an explicitly named safe element without enabling raw HTML.
export function remarkRustyNotesUnderline() {
  return (tree: MarkdownNode) => {
    function visit(node: MarkdownNode) {
      if (!node.children || node.type === "code" || node.type === "inlineCode") return;
      // Parse child formatting first, then pair delimiters across inline siblings.
      // Bold, emphasis and links are separate nodes in the Markdown tree.
      const tokens: MarkdownNode[] = [];
      for (const child of node.children) {
        visit(child);
        if (child.type !== "text" || !child.value?.includes("++")) {
          tokens.push(child);
          continue;
        }
        for (const part of child.value.split(/(\+\+)/)) {
          if (part) tokens.push({ type: part === "++" ? "underlineDelimiter" : "text", value: part });
        }
      }
      const children: MarkdownNode[] = [];
      for (let i = 0; i < tokens.length; i++) {
        const token = tokens[i];
        if (token.type !== "underlineDelimiter") { children.push(token); continue; }
        let end = i + 1;
        while (end < tokens.length && tokens[end].type !== "underlineDelimiter" &&
          !(tokens[end].type === "text" && tokens[end].value?.includes("\n")) &&
          tokens[end].type !== "break") end++;
        if (end > i + 1 && tokens[end]?.type === "underlineDelimiter") {
          children.push({ type: "strong", data: { hName: "u" }, children: tokens.slice(i + 1, end) });
          i = end;
        } else {
          children.push({ type: "text", value: "++" });
        }
      }
      node.children = children;
    }
    visit(tree);
  };
}

export function previewUrl(value: string | undefined, image = false): string | null {
  if (!value) return null;
  try {
    const url = new URL(value);
    if (url.username || url.password || (url.protocol !== "https:" && (image || url.protocol !== "http:"))) return null;
    return url.href;
  } catch {
    return null;
  }
}

function PreviewLink({ href, children }: { href: string; children: ReactNode }) {
  const [failed, setFailed] = useState(false);
  return h("span", null,
    h("button", { className: "preview-link", type: "button", title: href,
      onClick: () => { setFailed(false); void openUrl(href).catch(() => setFailed(true)); } }, children),
    failed && h("span", { role: "alert" }, " Could not open link."),
  );
}

function PreviewImage({ src, alt }: { src: string; alt: string }) {
  const [loaded, setLoaded] = useState(false);
  const [failed, setFailed] = useState(false);
  if (failed) return h("span", { role: "status" }, `Could not load image: ${alt}`);
  if (loaded) return h("img", { src, alt, referrerPolicy: "no-referrer", onError: () => setFailed(true) });
  return h("button", { type: "button", className: "preview-link", title: src, onClick: () => setLoaded(true) }, `Load image: ${alt}`);
}

function previewComponents(interactive: boolean): Components {
  return {
    a: ({ children, href }) => {
      const safe = interactive ? previewUrl(href) : null;
      return safe ? h(PreviewLink, { key: safe, href: safe, children }) : h("span", { className: "preview-link" }, children);
    },
    img: ({ src, alt }) => {
      const safe = interactive ? previewUrl(src, true) : null;
      const description = alt || "no description";
      return safe ? h(PreviewImage, { key: safe, src: safe, alt: description }) :
        h("span", { className: "preview-image" }, `[Image: ${description} — not loaded]`);
    },
    input: ({ checked }) => h("input", { type: "checkbox", checked: !!checked, disabled: true, readOnly: true, "aria-label": checked ? "Completed task" : "Incomplete task" }),
  };
}
const allowed = ["p", "h1", "h2", "h3", "h4", "h5", "h6", "br", "hr", "blockquote", "ul", "ol", "li", "strong", "em", "del", "a", "img", "pre", "code", "table", "thead", "tbody", "tr", "th", "td", "input", "section", "sup"];

export const MarkdownPreview = memo(function MarkdownPreview({ content, interactive = true }: { content: string; interactive?: boolean }) {
  if (content.length > MAX_PREVIEW_CHARACTERS) {
    return h("p", { role: "status" }, "This note is too large to preview (limit: 100,000 characters). Switch to Edit to read or change the full Markdown. Your note is unchanged.");
  }
  if (!content.trim()) return h("p", { className: "preview-empty" }, "This note is empty. Switch to Edit to add text.");
  return h(Markdown, { remarkPlugins: [remarkGfm, remarkRustyNotesUnderline], skipHtml: true, allowedElements: [...allowed, "u"], components: previewComponents(interactive), children: content });
});

export class PreviewBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() {
    return this.state.failed
      ? h("p", { role: "alert" }, "This note could not be previewed. Switch to Edit to read its Markdown. Your note is unchanged.")
      : this.props.children;
  }
}
