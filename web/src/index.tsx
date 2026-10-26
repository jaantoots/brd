/* @refresh reload */
import { Route, Router } from "@solidjs/router";
import { render } from "solid-js/web";
import { startEvents } from "./api";
import "./styles.css";
import { Toasts } from "./toast";
import { BoardSettings } from "./views/BoardSettings";
import { Boards } from "./views/Boards";
import { BoardView } from "./views/BoardView";
import { ItemPanel } from "./views/ItemPanel";

startEvents();

render(
  () => (
    <>
      <Router>
        <Route path="/" component={Boards} />
        <Route path="/b/:slug" component={BoardView}>
          <Route path="/" />
          <Route path="/i/:id" component={ItemPanel} />
          <Route path="/settings" component={BoardSettings} />
        </Route>
        <Route path="*" component={() => <div class="empty"><p>Not found.</p><a href="/">Boards</a></div>} />
      </Router>
      <Toasts />
    </>
  ),
  document.getElementById("root")!,
);
