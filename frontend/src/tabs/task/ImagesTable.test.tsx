import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ImagesTable } from "./ImagesTable";
import type { ImageResponse } from "../../api/types";

function image(overrides: Partial<ImageResponse> = {}): ImageResponse {
  return {
    id: 1,
    uuid: "img-u1",
    task_id: 10,
    task_image_number: 1,
    profile: "release",
    context_hash: "abc",
    image_ref: "registry/img:abc",
    commit: "0123456789abcdef",
    status: "ready",
    aliases: ["latest-release"],
    started_at: null,
    finished_at: null,
    ...overrides,
  };
}

describe("<ImagesTable>", () => {
  it("shows an empty state when there are no images", () => {
    render(<ImagesTable images={[]} onSelect={vi.fn()} />);
    expect(screen.getByText(/образов нет/i)).toBeInTheDocument();
  });

  it("renders rows with status, profile, short hash and aliases", () => {
    render(<ImagesTable images={[image()]} onSelect={vi.fn()} />);
    expect(screen.getByText("ready")).toBeInTheDocument();
    expect(screen.getByText("release")).toBeInTheDocument();
    expect(screen.getByText("0123456789")).toBeInTheDocument();
    expect(screen.getByText("latest-release")).toBeInTheDocument();
  });

  it("calls onSelect with the image id when a row is clicked", async () => {
    const onSelect = vi.fn();
    render(<ImagesTable images={[image({ id: 7 })]} onSelect={onSelect} />);
    await userEvent.click(screen.getByText("release"));
    expect(onSelect).toHaveBeenCalledWith(7);
  });
});
