import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { Section } from "./Section";
import { EmptyState } from "./EmptyState";
import { LoadingState } from "./LoadingState";
import { ErrorLine } from "./ErrorLine";
import { Kv } from "./Kv";

describe("<Section>", () => {
  it("renders the title and children", () => {
    render(
      <Section title="Заголовок">
        <div>тело</div>
      </Section>,
    );
    expect(screen.getByText("Заголовок")).toBeInTheDocument();
    expect(screen.getByText("тело")).toBeInTheDocument();
  });
});

describe("<EmptyState>", () => {
  it("renders the given text", () => {
    render(<EmptyState text="ничего нет" />);
    expect(screen.getByText("ничего нет")).toBeInTheDocument();
  });
});

describe("<LoadingState>", () => {
  it("renders a loading message", () => {
    render(<LoadingState />);
    expect(screen.getByText("загрузка…")).toBeInTheDocument();
  });
});

describe("<ErrorLine>", () => {
  it("renders the message when present", () => {
    render(<ErrorLine message="что-то сломалось" />);
    expect(screen.getByText("что-то сломалось")).toBeInTheDocument();
  });

  it("renders nothing when the message is empty", () => {
    const { container } = render(<ErrorLine message="" />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe("<Kv>", () => {
  it("renders a key/value pair", () => {
    render(<Kv label="Статус" value="running" />);
    expect(screen.getByText("Статус")).toBeInTheDocument();
    expect(screen.getByText("running")).toBeInTheDocument();
  });
});
