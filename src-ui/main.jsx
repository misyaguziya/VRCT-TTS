import React from "react";
import ReactDOM from "react-dom/client";
import { Provider } from "jotai";
import "./css/root.css";
import "./app.css";
import { App } from "./App.jsx";

ReactDOM.createRoot(document.getElementById("root")).render(
    <React.StrictMode>
        <Provider>
            <App />
        </Provider>
    </React.StrictMode>
);
