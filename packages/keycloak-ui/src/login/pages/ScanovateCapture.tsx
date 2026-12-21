// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {
    useCallback,
    useEffect,
    useMemo,
    useReducer,
    useRef,
    useState,
    type Dispatch,
    type ReactNode,
    type RefObject,
} from "react"
import {kcSanitize} from "keycloakify/lib/kcSanitize"
import Box from "@mui/material/Box"
import Button from "@mui/material/Button"
import {SymbolTone, TemplateLayout, type TemplateLabel} from "../Template"
import {ArrowIcon, CameraOffIcon, CheckIcon} from "../icons"
import type {MessageKey} from "../i18n"
import {
    acceptsMessage,
    askFaceVerdict,
    captureEvent,
    captureReducer,
    initialCaptureState,
    parseScanovateMessage,
    shownProblem,
    type CaptureEvent,
} from "../scanovate/capture"
import {
    CameraFacing,
    canChooseCamera,
    clearanceAround,
    frameDevices,
    mostCameras,
    otherFacing,
    shownCamera,
    startingFacing,
    deviceStorage,
    storeFacing,
    storedFacing,
    touchesFrameCamera,
    watchFrame,
    watchRearCamera,
    type CameraSeen,
    type CameraUsed,
    type Clearance,
} from "../scanovate/camera"
import {
    ACTION_PARAM,
    CAMERA_DETAIL_PARAM,
    CAMERA_FACING_PARAM,
    CAMERA_LABEL_PARAM,
    CAMERA_REQUESTED_PARAM,
    CAMERA_ZOOM_PARAM,
    CaptureAction,
    DEVICE_DESKTOP_SITE_PARAM,
    DEVICE_IPAD_BROWSER_PARAM,
    DEVICE_IPAD_PARAM,
    DEVICE_ORIENTATION_PARAM,
    DEVICE_TOUCH_PARAM,
    DEVICE_UA_PARAM,
    FACE_CAMERA_DETAIL_PARAM,
    FACE_CAMERA_LABEL_PARAM,
} from "../scanovate/form"
import type {ScanovatePageProps} from "../scanovate/pageProps"
import {HoldingCamera} from "../scanovate/HoldingCamera"
import {keepLaidOut} from "../scanovate/layout"
import {AttemptsLeft, CameraSwitch} from "../scanovate/parts"
import {
    DesktopSite,
    desktopSiteFor,
    enrollmentStartUrl,
    faceCheckFor,
    IPadBrowser,
    iPadBrowserFor,
    isIPad,
    orientationOf,
    showsCenterStageTip,
    userAgentClass,
} from "../scanovate/device"
import {IPadHint} from "../scanovate/IPadHint"
import {EnrollmentStep, documentName, enrollmentFrame, textFor, type Text} from "../scanovate/text"
import {CaptureProblem, CaptureStage, ScanovateMessageKind} from "../scanovate/types"
import {stepBack} from "../stepBack"

// A browser setting the face check needs changed, asked before any camera opens.
type SettingCard = {title: MessageKey; text: MessageKey; steps: MessageKey[]}

const DESKTOP_SITE_CARD: SettingCard = {
    title: "scanovateDesktopSiteTitle",
    text: "scanovateDesktopSiteText",
    steps: [
        "scanovateDesktopSiteMenu",
        "scanovateDesktopSiteSettings",
        "scanovateDesktopSitePortrait",
    ],
}

const IPAD_CHROME_CARD: SettingCard = {
    title: "scanovateIPadChromeTitle",
    text: "scanovateIPadChromeText",
    steps: ["scanovateIPadChromeMenu", "scanovateIPadChromeCheck"],
}

const PROBLEMS: Record<CaptureProblem, [MessageKey, MessageKey]> = {
    [CaptureProblem.Camera]: ["scanovateCameraProblemTitle", "scanovateCameraProblemText"],
    [CaptureProblem.CameraDismissed]: [
        "scanovateCameraDismissedTitle",
        "scanovateCameraDismissedText",
    ],
    [CaptureProblem.FaceNotConfirmed]: ["scanovateFaceRetryTitle", "scanovateFaceRetryText"],
    [CaptureProblem.Expired]: ["scanovateSessionExpiredTitle", "scanovateSessionExpiredText"],
    [CaptureProblem.InvalidToken]: ["scanovateStartAgainTitle", "scanovateStartAgainText"],
    [CaptureProblem.Closed]: ["scanovateClosedTitle", "scanovateClosedText"],
    [CaptureProblem.Upload]: ["scanovateUploadProblemTitle", "scanovateUploadProblemText"],
    [CaptureProblem.Generic]: ["scanovateProblemTitle", "scanovateProblemText"],
}

// The embedded Scanovate page of each step, and how the page presents it.
type FrameStage = CaptureStage.Document | CaptureStage.Face
const FRAMES: Record<FrameStage, {title: MessageKey; lead: MessageKey; frame: MessageKey}> = {
    [CaptureStage.Document]: {
        title: "scanovateDocumentStepTitle",
        lead: "scanovateDocumentStepLead",
        frame: "scanovateDocumentFrameTitle",
    },
    [CaptureStage.Face]: {
        title: "scanovateFaceStepTitle",
        lead: "scanovateFaceStepLead",
        frame: "scanovateFaceFrameTitle",
    },
}

// The face check is guided on the devices that need it (device.ts).
const startingState = (holding: boolean) => initialCaptureState(holding, faceCheckFor())

export default function ScanovateCapture(props: ScanovatePageProps<"scanovate-capture.ftl">) {
    const {kcContext, i18n, Template, doUseDefaultCss, classes} = props
    const {scanovate, url} = kcContext
    const text = textFor(kcContext, i18n)
    const [state, dispatch] = useReducer(
        captureReducer,
        scanovate.holding !== undefined,
        startingState
    )
    const formRef = useRef<HTMLFormElement | null>(null)
    // After the face check, while the page asks Keycloak whether it passed.
    const [confirming, setConfirming] = useState(false)
    const livenessResult = scanovate.holding?.livenessResult
    const stage = state.stage
    // A failed face check goes straight to Keycloak's verdict, and its retry,
    // rather than after the photo holding the document, which can't change it.
    const frameDispatch = useCallback(
        (event: CaptureEvent) => {
            if (
                event.type !== "done" ||
                stage !== CaptureStage.Face ||
                livenessResult === undefined
            ) {
                dispatch(event)
                return
            }
            setConfirming(true)
            void askFaceVerdict(
                (url, init) => window.fetch(url, init),
                livenessResult.url,
                livenessResult.token
            ).then((passed) => {
                setConfirming(false)
                dispatch(passed === false ? {type: "faceFailed"} : {type: "done"})
            })
        },
        [stage, livenessResult, dispatch]
    )
    // The camera of the document scan: as last chosen on this device, and
    // until then the one the realm starts with.
    const [facing, setFacing] = useState(() =>
        storedFacing(deviceStorage(), startingFacing(scanovate.documentCamera))
    )
    // The camera the document scan opened, when the page could see it.
    const [camera, setCamera] = useState<CameraUsed | null>(null)
    const frameRef = useRef<HTMLIFrameElement | null>(null)
    const cameras = useCameraCount(state.stage === CaptureStage.Document, frameRef)
    // iPads are supported. Their front camera may be reframed by Center Stage,
    // which a page cannot turn off: the face check carries a tip that the voter
    // can close, and is guided there, by the device alone (sequentech/meta#15697).
    const onIPad = useMemo(() => isIPad(), [])
    const [tipDismissed, setTipDismissed] = useState(false)
    // A tablet showing the desktop site can't start the face check: the voter
    // is asked to turn it off before any camera opens.
    const [desktopSite, setDesktopSite] = useState(() => desktopSiteFor())
    // Chrome on an iPad without Request Desktop Site is asked to turn it on,
    // also before any camera opens, since turning it on reloads the page.
    // Safari and every other browser go straight on.
    const [iPadBrowser, setIPadBrowser] = useState(() => iPadBrowserFor())
    const faceCamera = useShownCamera(state.stage === CaptureStage.Face, frameRef)
    const userAgent = useMemo(() => userAgentClass(), [])
    const device: DeviceReport = {
        userAgent,
        touchPoints: navigator.maxTouchPoints ?? 0,
        onIPad,
        desktopSite,
        iPadBrowser,
        faceCamera,
    }

    // Keycloak has the results from Scanovate already: the form only moves the flow on.
    useEffect(() => {
        if (state.stage !== CaptureStage.Checking) return
        const form = formRef.current
        if (form === null) return
        // Safari before 16 has no requestSubmit.
        if ("requestSubmit" in form) {
            form.requestSubmit()
        } else {
            HTMLFormElement.prototype.submit.call(form)
        }
    }, [state.stage])

    const card = {
        kcContext,
        i18n,
        doUseDefaultCss,
        classes,
        ...enrollmentFrame(kcContext, i18n, EnrollmentStep.VerifyIdentity),
        back: stepBack(kcContext, text("enrollmentBack")),
    }

    const settingCard = (setting: SettingCard, onContinue: () => void) => {
        const title = text(setting.title)
        const body = text(setting.text)
        const check = text("scanovateDesktopSiteCheck")
        const anyway = text("scanovateDesktopSiteContinue")
        return (
            <Template
                {...card}
                displayMessage={false}
                symbol={<CameraOffIcon />}
                symbolTone={SymbolTone.Warning}
                headerNode={title.text}
                titleLang={title.lang}
            >
                <p className="auth-lead" lang={body.lang}>
                    {body.text}
                </p>
                <ol className="scanovate-desktop-site-steps">
                    {setting.steps.map((key) => {
                        const step = text(key)
                        return (
                            <li key={key} lang={step.lang}>
                                {step.text}
                            </li>
                        )
                    })}
                </ol>
                {/* A new page, with whatever the browser now sends: checked again. */}
                <Box
                    component="form"
                    method="post"
                    action={url.loginAction}
                    className="auth-actions"
                >
                    <input type="hidden" name={ACTION_PARAM} value={CaptureAction.Retry} />
                    <DeviceFields device={device} />
                    <Button
                        type="submit"
                        variant="contained"
                        fullWidth
                        className="auth-submit"
                        endIcon={<ArrowIcon />}
                        lang={check.lang}
                    >
                        {check.text}
                    </Button>
                    {/* The check can be wrong: it never keeps a voter out. */}
                    <Button
                        type="button"
                        variant="text"
                        size="small"
                        onClick={onContinue}
                        lang={anyway.lang}
                    >
                        {anyway.text}
                    </Button>
                </Box>
            </Template>
        )
    }

    if (desktopSite === DesktopSite.Found) {
        return settingCard(DESKTOP_SITE_CARD, () => setDesktopSite(DesktopSite.Continued))
    }

    if (iPadBrowser === IPadBrowser.Found) {
        return settingCard(IPAD_CHROME_CARD, () => setIPadBrowser(IPadBrowser.Continued))
    }

    if (state.stage === CaptureStage.Checking || confirming) {
        const title = text("scanovateCheckingTitle")
        return (
            <Template
                {...card}
                displayMessage={false}
                symbol={<span className="spin" />}
                headerNode={title.text}
                titleLang={title.lang}
            >
                <Checking text={text} />
                {state.stage === CaptureStage.Checking && (
                    <form ref={formRef} method="post" action={url.loginAction} hidden>
                        <input type="hidden" name={ACTION_PARAM} value={CaptureAction.Capture} />
                        <input
                            type="hidden"
                            name={CAMERA_REQUESTED_PARAM}
                            value={facing === CameraFacing.Front ? "front" : "back"}
                        />
                        <input
                            type="hidden"
                            name={CAMERA_FACING_PARAM}
                            value={camera?.facing ?? "unknown"}
                        />
                        <input
                            type="hidden"
                            name={CAMERA_LABEL_PARAM}
                            value={camera?.label ?? ""}
                        />
                        <input
                            type="hidden"
                            name={CAMERA_ZOOM_PARAM}
                            value={String(camera?.zoomed ?? false)}
                        />
                        <input
                            type="hidden"
                            name={CAMERA_DETAIL_PARAM}
                            value={camera?.detail ?? ""}
                        />
                        <DeviceFields device={device} />
                    </form>
                )}
            </Template>
        )
    }

    if (state.problem !== null) {
        const problem = shownProblem(state.problem, state.faceCheck)
        const [titleKey, bodyKey] = PROBLEMS[problem]
        const title = text(titleKey)
        const body = text(bodyKey)
        return (
            <Template
                {...card}
                displayMessage={false}
                symbol={<CameraOffIcon />}
                symbolTone={SymbolTone.Warning}
                headerNode={title.text}
                titleLang={title.lang}
            >
                <p className="auth-lead" lang={body.lang}>
                    {body.text}
                </p>
                {state.stage === CaptureStage.Face && onIPad && (
                    <IPadHint text={text} startUrl={enrollmentStartUrl(kcContext)} />
                )}
                <ProblemActions
                    text={text}
                    loginAction={url.loginAction}
                    canTryAgain={
                        problem !== CaptureProblem.InvalidToken &&
                        problem !== CaptureProblem.CameraDismissed
                    }
                    // Only the face check once more here (sequentech/meta#15788).
                    canStartOver={problem !== CaptureProblem.FaceNotConfirmed}
                    onTryAgain={() => dispatch({type: "tryAgain"})}
                />
            </Template>
        )
    }

    // The three camera steps share one layout: the camera over the whole
    // window, so it is what the voter sees from the start of each step.
    const page = {kcContext, i18n, doUseDefaultCss, classes, Template}

    if (state.stage === CaptureStage.Holding && scanovate.holding !== undefined) {
        return (
            <CaptureWindow
                {...page}
                title={text("scanovateHoldingStepTitle")}
                lead={text(
                    "scanovateHoldingStepLead",
                    documentName(kcContext, i18n, scanovate.documentType).text
                )}
                headingShown
            >
                <HoldingCamera
                    key={state.attempt}
                    text={text}
                    holding={scanovate.holding}
                    documentType={scanovate.documentType}
                    dispatch={dispatch}
                />
            </CaptureWindow>
        )
    }

    const frame = FRAMES[state.stage as FrameStage]
    const service = state.stage === CaptureStage.Document ? scanovate.ocr : scanovate.liveness
    const message = state.stage === CaptureStage.Document ? kcContext.message : undefined
    const attemptsUsed = scanovate.attemptsLeft < scanovate.maxAttempts
    const ownOrigin = (url: string) => canChooseCamera(url, window.location.href)
    // Only the document scan picks a side, and only a page of this origin can
    // be told which. The face check's camera is left entirely as Liveness Plus
    // opens it, unzoomed too: its injection attack detection looks for changes.
    const cameraChoice = touchesFrameCamera(state.stage, service.url, window.location.href)
    // Pages of this origin follow each other in one frame: Safari remembers
    // that the voter allowed the camera for the frame that asked, and a new
    // frame for the face check has it ask the voter again.
    const oneFrame = ownOrigin(scanovate.ocr.url) && ownOrigin(scanovate.liveness.url)
    const switchLabel = text(
        facing === CameraFacing.Rear ? "scanovateUseFrontCamera" : "scanovateUseRearCamera"
    )
    return (
        <CaptureWindow
            {...page}
            // Both take the whole window. Over the document scan's camera the
            // mark and the switch keep clear of the frame the document goes in,
            // and a note has a strip under the camera; nothing of ours is over
            // the face check's page (auth.css).
            className={
                state.stage === CaptureStage.Document
                    ? "scanovate-window-document"
                    : "scanovate-window-face"
            }
            title={text(frame.title)}
            lead={text(frame.lead, documentName(kcContext, i18n, scanovate.documentType).text)}
        >
            <ScanovateFrame
                // A new mount opens a new Scanovate session with the same token.
                // The other camera opens the page again, in the same frame.
                key={oneFrame ? `${state.attempt}` : `${state.stage}-${state.attempt}`}
                frameRef={frameRef}
                url={service.url}
                title={text(frame.frame)}
                dispatch={frameDispatch}
                facing={cameraChoice ? facing : undefined}
                onCamera={setCamera}
                // The document page's layout does not always follow a turn of
                // the device by itself. Only a page of this origin can be asked.
                laidOutAgain={cameraChoice}
            />
            {cameraChoice && cameras > 1 && (
                <CameraSwitch
                    label={switchLabel}
                    onClick={() => {
                        const chosen = otherFacing(facing)
                        storeFacing(deviceStorage(), chosen)
                        setFacing(chosen)
                    }}
                />
            )}
            {/* On an iPad, a tip under the face check; it can be closed. */}
            {showsCenterStageTip(state.stage, onIPad, tipDismissed) && (
                <CenterStageTip
                    text={text}
                    desktopSiteHint={iPadBrowser === IPadBrowser.Continued}
                    onClose={() => setTipDismissed(true)}
                />
            )}
            {/* In a strip under the document scan's camera. Nothing of ours is
                over the face check's page. */}
            {state.stage === CaptureStage.Document && (message !== undefined || attemptsUsed) && (
                <div className="scanovate-window-note">
                    {message !== undefined && (
                        <p
                            role={message.type === "error" ? "alert" : "status"}
                            dangerouslySetInnerHTML={{__html: kcSanitize(message.summary)}}
                        />
                    )}
                    {attemptsUsed && (
                        <AttemptsLeft text={text} attemptsLeft={scanovate.attemptsLeft} />
                    )}
                </div>
            )}
        </CaptureWindow>
    )
}

/**
 * How many cameras the device has, while `watching`.
 *
 * A browser lists one camera until the voter has allowed the camera, which
 * happens inside Scanovate's page, so the count is taken again every second
 * until there is more than one; and Safari goes on listing one to this page,
 * so the count is also taken where the camera was allowed, in the frame. Once
 * there is more than one the count stays: the switch is not taken away.
 */
function useCameraCount(watching: boolean, frame: RefObject<HTMLIFrameElement | null>): number {
    const [count, setCount] = useState(0)
    useEffect(() => {
        if (!watching || count > 1) return
        let stopped = false
        const look = () =>
            void mostCameras([navigator.mediaDevices, frameDevices(frame.current)]).then(
                (found) => {
                    if (!stopped) setCount(found)
                }
            )
        look()
        const timer = window.setInterval(look, 1000)
        return () => {
            stopped = true
            window.clearInterval(timer)
        }
    }, [watching, count, frame])
    return count
}

/**
 * The camera the face check's page shows, while `watching`, read every second
 * and kept once seen. Nothing of it is asked for or changed. Nothing for a page
 * of another origin.
 */
function useShownCamera(
    watching: boolean,
    frame: RefObject<HTMLIFrameElement | null>
): CameraSeen | null {
    const [seen, setSeen] = useState<CameraSeen | null>(null)
    useEffect(() => {
        if (!watching) return
        const look = () => {
            const camera = shownCamera(frame.current)
            if (camera === null) return
            setSeen((last) =>
                last?.label === camera.label && last.detail === camera.detail ? last : camera
            )
        }
        look()
        const timer = window.setInterval(look, 1000)
        return () => window.clearInterval(timer)
    }, [watching, frame])
    return seen
}

/** What Keycloak's log is told of the device: technical data, nothing of the voter. */
type DeviceReport = {
    userAgent: string
    touchPoints: number
    onIPad: boolean
    desktopSite: DesktopSite
    iPadBrowser: IPadBrowser
    faceCamera: CameraSeen | null
}

function DeviceFields({device}: {device: DeviceReport}) {
    return (
        <>
            <input type="hidden" name={DEVICE_UA_PARAM} value={device.userAgent} />
            <input type="hidden" name={DEVICE_TOUCH_PARAM} value={String(device.touchPoints)} />
            <input type="hidden" name={DEVICE_IPAD_PARAM} value={String(device.onIPad)} />
            <input type="hidden" name={DEVICE_ORIENTATION_PARAM} value={orientationOf()} />
            <input type="hidden" name={DEVICE_DESKTOP_SITE_PARAM} value={device.desktopSite} />
            <input type="hidden" name={DEVICE_IPAD_BROWSER_PARAM} value={device.iPadBrowser} />
            <input
                type="hidden"
                name={FACE_CAMERA_LABEL_PARAM}
                value={device.faceCamera?.label ?? ""}
            />
            <input
                type="hidden"
                name={FACE_CAMERA_DETAIL_PARAM}
                value={device.faceCamera?.detail ?? ""}
            />
        </>
    )
}

/**
 * The layout of every camera step: the camera covers the whole window.
 *
 * The face check needs it (ID R&D's face capture inside Scanovate's page takes
 * a frame much smaller than the window for open DevTools, and refuses to
 * start), and the other steps follow it so that the voter sees one layout. The
 * way out of a step is its close button, which leads to the card that offers
 * to try again, start over or go back.
 */
/**
 * The non-blocking Center Stage tip shown under the face check on an iPad.
 * Chrome without Request Desktop Site, gone on anyway, is also told how to
 * turn it on.
 */
function CenterStageTip({
    text,
    desktopSiteHint,
    onClose,
}: {
    text: Text
    desktopSiteHint: boolean
    onClose: () => void
}) {
    const tip = text("scanovateIPadTip")
    const chrome = text("scanovateIPadChromeTip")
    const close = text("scanovateIPadTipClose")
    return (
        <div className="scanovate-window-note" role="note" data-testid="center-stage-tip">
            <p lang={tip.lang}>{tip.text}</p>
            {desktopSiteHint && <p lang={chrome.lang}>{chrome.text}</p>}
            <Button type="button" variant="text" size="small" onClick={onClose} lang={close.lang}>
                {close.text}
            </Button>
        </div>
    )
}

function CaptureWindow(
    props: Pick<
        ScanovatePageProps<"scanovate-capture.ftl">,
        "kcContext" | "i18n" | "doUseDefaultCss" | "classes" | "Template"
    > & {
        title: TemplateLabel
        lead: TemplateLabel
        // Scanovate's pages show their own title: only the page's own camera shows this one.
        headingShown?: boolean
        // Which camera step this is, for its layout (auth.css).
        className?: string
        children: ReactNode
    }
) {
    const {Template, title, lead, headingShown = false, className, children, ...template} = props
    return (
        <Template
            {...template}
            layout={TemplateLayout.Fullscreen}
            displayMessage={false}
            headerNode={title.text}
        >
            <div className={className ? `scanovate-window ${className}` : "scanovate-window"}>
                {children}
                <div className={headingShown ? "scanovate-window-heading" : "auth-visually-hidden"}>
                    <h1 id="kc-page-title" lang={title.lang}>
                        {title.text}
                    </h1>
                    <p lang={lead.lang}>{lead.text}</p>
                </div>
            </div>
        </Template>
    )
}

// What this page lays over the document scan's camera.
const OVERLAYS = ".auth-fullscreen-brand, .scanovate-camera-switch, .scanovate-window-note"

/** How far the frame the document goes in keeps from the edges of `frame`'s page. */
function overlayClearance(frame: HTMLIFrameElement): Clearance {
    const overlays = frame.ownerDocument.querySelectorAll(OVERLAYS)
    return clearanceAround(
        frame.getBoundingClientRect(),
        Array.from(overlays, (overlay) => overlay.getBoundingClientRect())
    )
}

/** The document a frame shows; null for a page of another origin. */
function frameDocument(frame: HTMLIFrameElement | null): Document | null {
    try {
        return frame?.contentDocument ?? null
    } catch {
        return null
    }
}

/**
 * One of Scanovate's own capture pages, embedded as its integration guide asks,
 * over the whole capture window.
 *
 * While it stays mounted, a new `url` opens in the same frame, in place of
 * the page that finished: no step is added to the browser's Back. So does the
 * page again for another camera, which it opens once: Safari keeps the
 * voter's answer about the camera for the frame, and a new frame asks again.
 */
function ScanovateFrame(props: {
    frameRef: RefObject<HTMLIFrameElement | null>
    url: string
    title: TemplateLabel
    dispatch: Dispatch<CaptureEvent>
    // The camera the page is to open, where this page can tell it.
    facing?: CameraFacing
    // Hears which camera the document scan opened.
    onCamera?: (used: CameraUsed) => void
    // Whether to have the page lay itself out again after the device is turned.
    laidOutAgain?: boolean
}) {
    const {frameRef: ref, url, title, dispatch, facing, onCamera, laidOutAgain = false} = props
    // The page the frame starts with; later ones are opened in it.
    const [first] = useState(url)
    const shown = useRef({url, facing})
    // The page that finished has no more to say, while the next one loads.
    const finished = useRef<Document | null>(null)

    useEffect(() => {
        if (shown.current.url === url && shown.current.facing === facing) return
        shown.current = {url, facing}
        finished.current = frameDocument(ref.current)
        ref.current?.contentWindow?.location.replace(new URL(url, window.location.href).href)
    }, [url, facing, ref])

    // The rear camera is what the page opens by itself: nothing to tell it,
    // only its laptop mirror to undo where a tablet asks for desktop sites.
    useEffect(() => {
        const frame = ref.current
        if (facing === undefined || frame === null) return
        const clearance = () => overlayClearance(frame)
        return facing === CameraFacing.Front
            ? watchFrame(frame, facing, undefined, onCamera, clearance)
            : watchRearCamera(frame, undefined, clearance)
    }, [facing, ref, onCamera])

    useEffect(() => {
        if (!laidOutAgain || ref.current === null) return
        return keepLaidOut(ref.current)
    }, [laidOutAgain, ref])

    useEffect(() => {
        const listen = (event: MessageEvent) => {
            if (!acceptsMessage(event, ref.current?.contentWindow, window.location.origin, url)) {
                return
            }
            const message = parseScanovateMessage(event.data)
            if (message === null) return
            const speaking = frameDocument(ref.current)
            if (speaking !== null && speaking === finished.current) return
            if (message.kind === ScanovateMessageKind.Done) finished.current = speaking
            dispatch(captureEvent(message))
        }
        window.addEventListener("message", listen)
        return () => window.removeEventListener("message", listen)
    }, [url, dispatch, ref])

    return (
        <div className="scanovate-frame">
            <iframe
                ref={ref}
                src={first}
                title={title.text}
                lang={title.lang}
                allow="camera *; microphone *"
                onLoad={(event) => event.currentTarget.contentWindow?.focus()}
            />
        </div>
    )
}

function ProblemActions(props: {
    text: Text
    loginAction: string
    canTryAgain: boolean
    canStartOver?: boolean
    onTryAgain: () => void
}) {
    const {text, loginAction, canTryAgain, canStartOver = true, onTryAgain} = props
    const tryAgain = text("scanovateTryAgain")
    const startOver = text("scanovateStartOver")
    // Start over: new one-time tokens from Keycloak, without using up an attempt.
    return (
        <Box component="form" method="post" action={loginAction} className="auth-actions">
            <input type="hidden" name={ACTION_PARAM} value={CaptureAction.Retry} />
            {canTryAgain && (
                <Button
                    type="button"
                    variant="contained"
                    fullWidth
                    className="auth-submit"
                    endIcon={<ArrowIcon />}
                    onClick={onTryAgain}
                    lang={tryAgain.lang}
                >
                    {tryAgain.text}
                </Button>
            )}
            {canStartOver && (
                <Button
                    type="submit"
                    variant={canTryAgain ? "outlined" : "contained"}
                    fullWidth
                    className={canTryAgain ? undefined : "auth-submit"}
                    endIcon={canTryAgain ? undefined : <ArrowIcon />}
                    lang={startOver.lang}
                >
                    {startOver.text}
                </Button>
            )}
        </Box>
    )
}

function Checking({text}: {text: Text}) {
    const lead = text("scanovateCheckingLead")
    const steps: [MessageKey, string][] = [
        ["scanovateCheckingScanned", "done"],
        ["scanovateCheckingVerifying", "current"],
        ["scanovateCheckingReading", ""],
    ]
    return (
        <>
            <p className="auth-lead" lang={lead.lang} role="status">
                {lead.text}
            </p>
            <ol className="auth-timeline">
                {steps.map(([key, state]) => {
                    const label = text(key)
                    return (
                        <li
                            key={key}
                            className={state || undefined}
                            aria-current={state === "current" ? "step" : undefined}
                        >
                            <span className="mark" aria-hidden="true">
                                {state === "done" && <CheckIcon />}
                            </span>
                            <div>
                                <strong lang={label.lang}>{label.text}</strong>
                            </div>
                        </li>
                    )
                })}
            </ol>
        </>
    )
}
