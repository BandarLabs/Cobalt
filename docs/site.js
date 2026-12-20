"use strict";

// The tour is a recording of the reader's own screen, shown inside a drawn
// reader. A browser's player bar would sit on top of the very screen being
// shown, so the page offers one plain control beneath it instead. Without
// this script the video keeps the browser's controls and still plays.
const video = document.querySelector("#tour-video");
const control = document.querySelector("#tour-control");
const play = document.querySelector("#tour-play");
if (video && control && play) {
  video.controls = false;
  control.hidden = false;
  const label = () => {
    play.textContent = video.paused ? "Play the tour" : "Pause";
  };
  play.addEventListener("click", () => {
    if (video.paused) {
      video.play().catch(() => {
        video.controls = true;
        control.hidden = true;
      });
    } else {
      video.pause();
    }
  });
  video.addEventListener("play", label);
  video.addEventListener("pause", label);
}

// Keep the controls in sync with swipes, keyboard scrolling and window resizes.
const strip = document.querySelector("#mac-screens");
const nav = document.querySelector(".window-nav");
if (strip && nav && strip.children.length > 1) {
  const [previous, next] = nav.querySelectorAll("button");
  const position = nav.querySelector("span");
  const slides = strip.children;
  const step = () => slides[1].offsetLeft - slides[0].offsetLeft;
  const index = () => Math.max(0, Math.min(slides.length - 1, Math.round(strip.scrollLeft / step())));
  const update = () => {
    const current = index();
    previous.disabled = current === 0;
    next.disabled = current === slides.length - 1;
    const label = `${current + 1} of ${slides.length}`;
    if (position.textContent !== label) position.textContent = label;
  };
  previous.addEventListener("click", () => strip.scrollTo((index() - 1) * step(), 0));
  next.addEventListener("click", () => strip.scrollTo((index() + 1) * step(), 0));
  strip.addEventListener("scroll", update, { passive: true });
  window.addEventListener("resize", update);
  update();
  nav.hidden = false;
}
