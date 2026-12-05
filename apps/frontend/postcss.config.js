import tailwindcss from "tailwindcss";
import autoprefixer from "autoprefixer";
import containerScreens from "./postcss-container-screens.js";

// `containerScreens` runs last: it rewrites the width media queries Tailwind
// produced into container queries (see the file).
export default {
  plugins: [tailwindcss(), autoprefixer(), containerScreens()],
};
