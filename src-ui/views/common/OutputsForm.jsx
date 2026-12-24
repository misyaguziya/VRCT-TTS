// ルートごとの出力先 / モニター / 音量 / テスト音。初回セットアップ (音量なし) と設定で使う。
import { useAtomValue } from "jotai";
import { appStateAtom, devicesAtom, routeName, useCall, useDevices, useSaveRoute, useT } from "../../store.js";
import { DebouncedRange, DeviceSelect, Row, controls as c, setOutput } from "./controls.jsx";
import { Icon } from "./Icon.jsx";

/** モニターはボイチェン (自分の発話を仮想マイクへ出す) のときだけ意味がある */
export const hasMonitor = (route) => route.types.includes("SENT");

export const OutputsForm = ({ withVolume = true }) => {
    const T = useT();
    const routes = useAtomValue(appStateAtom).routes;
    const devices = useDevices();
    const save = useSaveRoute();
    const call = useCall();
    const noDevices = useAtomValue(devicesAtom)?.length === 0; // null = 取得前
    return [
        noDevices && <p key="none" className={`${c.warning} ${c.page_notice}`}>{T.devices_none}</p>,
        ...routes.map((route) => {
            const main = route.outputs[0] ?? "";
            const dev = devices.find((d) => (main ? d.id === main : d.isDefault));
            return (
                <section key={route.id} className={c.group} aria-label={routeName(route, T)}>
                    <div className={c.output_head}>
                        <h2 className={c.box_title}>{routeName(route, T)}</h2>
                        <button type="button" className={c.ghost} onClick={() => call("test_tone", { deviceId: main })}>
                            <Icon name="play" />{T.test_tone}
                        </button>
                    </div>
                    <Row label={T.output}>{(id) => (
                        <DeviceSelect id={id} value={main} devices={devices} onChange={(v) => save(setOutput(route, 0, v))} />
                    )}</Row>
                    {dev && dev.sampleRate > 0 && dev.sampleRate !== 48000 && (
                        <div className={c.warning}>{T.rate_warning(dev.sampleRate / 1000)}</div>
                    )}
                    {hasMonitor(route) && (
                        <Row label={T.monitor}>{(id) => (
                            <DeviceSelect id={id} value={route.outputs[1] ?? null} devices={devices} none={T.monitor_none}
                                onChange={(v) => save(setOutput(route, 1, v))} />
                        )}</Row>
                    )}
                    {withVolume && (
                        <Row label={T.volume}>{(id) => (
                            <DebouncedRange id={id} value={route.volume} min={0} max={1} step={0.01}
                                format={(v) => `${Math.round(v * 100)}%`} onCommit={(v) => save({ ...route, volume: v })} />
                        )}</Row>
                    )}
                </section>
            );
        }),
    ];
};
