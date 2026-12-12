import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { Platform, StyleSheet, useWindowDimensions, View, type ScrollViewInstance } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { BottomSheet, Button, ConfirmationDialog, Group, Host, NavigationStack, RNHostView, Text, Toolbar, ToolbarItem, VStack } from "@expo/ui/swift-ui";
import { ignoreSafeArea, presentationBackground, presentationDetents, presentationDragIndicator, type PresentationDetent } from "@expo/ui/swift-ui/modifiers";
import { askTranslation, closeMenuSubpageFromNative, confirmTranslation, isCurrentShowing, pageMenuHostGone, pageMenuPresentation, releaseTranslationAsk, type MenuPresentation } from "../../state/page/actions";
import { usePageUi } from "../../state/page/store";
import { useMenuModel, useMenuOpen, useMenuOpening, useMenuPage, usePageQuiet, useTranslationAsk } from "../../state/page/hooks";
import { markMenuPhase } from "../../state/page/menuTiming";
import { concentricRadius, menuLayout, modifierList, navigationBarHidden, settingsUIAvailable, tabsLayout } from "../ui";
import { screenCornerRadius } from "../../state/app/displayCorner";
import { pageMenuCards } from "./pageMenuTokens";
import type { Design } from "../../lib/design";
import { PageMenuWords, usePageMenuInk } from "./PageMenuWords";
import { SystemSitePage } from "./SystemSitePage";

const contentLaidOut = () => markMenuPhase("laidOut");
const presentationIgnored = () => undefined;
const UNMEASURED_DETENTS: PresentationDetent[] = ["medium", "large"];

let lastMenuHeight: number | null = null;

export const menuDetents = (height: number | null, bottomInset = 0): PresentationDetent[] => (height ? [{ height: Math.max(1, height - Math.max(0, Math.round(bottomInset))) }] : UNMEASURED_DETENTS);

export const usesSystemPageMenu = (design: Design) => design === "redesigned" && Platform.OS === "ios" && settingsUIAvailable();

export function SystemPageMenuHost({ tabId }: { tabId: string }) {
  const open = useMenuOpen();
  const [armed, setArmed] = useState(open);
  const quiet = usePageQuiet(tabId, armed);
  if (!armed && (open || quiet)) setArmed(true);
  const shownToken = useRef<number | null>(null);
  useEffect(() => () => pageMenuHostGone(shownToken.current), []);
  if (!armed && !open) return null;
  return <SystemPageMenu tabId={tabId} open={open} shownToken={shownToken} onPresentation={pageMenuPresentation} />;
}

type SystemPageMenuProps = { tabId: string; open: boolean; shownToken?: RefObject<number | null>; onPresentation: (presentation: MenuPresentation) => void };

export function SystemPageMenu({ tabId, open, shownToken, onPresentation }: SystemPageMenuProps) {
  const scroll = useRef<ScrollViewInstance | null>(null);
  const token = useMenuOpening();
  useLayoutEffect(() => {
    if (open) markMenuPhase("rendered");
  }, [open]);
  const presentation = (event: MenuPresentation) => {
    if (event.phase === "appear" && shownToken && event.token > 0) shownToken.current = event.token;
    if (event.phase === "dismiss" && isCurrentShowing(event.token) && !usePageUi.getState().menuOpen) scroll.current?.scrollTo({ y: 0, animated: false });
    onPresentation(event);
  };
  return (
    <Host testID="systemPageMenuSheet" style={styles.anchor} pointerEvents="none">
      <BottomSheet isPresented={open} keepsContentMounted presentationToken={token} onIsPresentedChange={presentationIgnored} onPresentation={presentation}>
        <SystemPageMenuContent tabId={tabId} scroll={scroll} token={token} />
      </BottomSheet>
    </Host>
  );
}

function SystemPageMenuContent({ tabId, scroll, token }: { tabId: string; token: number; scroll: RefObject<ScrollViewInstance | null> }) {
  const siteOpen = useMenuPage() === "siteSettings";
  const [menuHeight, setMenuHeight] = useState(lastMenuHeight);
  const insets = useSafeAreaInsets();
  const windowHeight = useWindowDimensions().height;
  const ink = usePageMenuInk();
  const outgrowsWindow = menuHeight !== null && menuHeight > windowHeight - insets.top - insets.bottom;
  const measured = (height: number) => {
    if (height <= 0) return;
    const fitted = Math.ceil(height);
    lastMenuHeight = fitted;
    setMenuHeight((now) => (now === fitted ? now : fitted));
  };
  return (
    <Group modifiers={[presentationDetents(siteOpen ? SITE_PAGE_DETENTS : menuDetents(menuHeight, insets.bottom)), presentationDragIndicator("hidden"), presentationBackground(ink.solid)]}>
      <PageMenuSheetWords tabId={tabId} scroll={scroll} token={token} siteOpen={siteOpen} sideInset={Math.max(insets.left, insets.right)} clearsBottomInset={outgrowsWindow} onContentHeight={measured} />
    </Group>
  );
}

const SCREEN_BOTTOM_RADIUS = Math.max(menuLayout.sheetRadius, screenCornerRadius(tabsLayout.displayCornerRadius));
const FLOATING_SHEET_INSET = 8;
const SITE_PAGE_DETENTS: PresentationDetent[] = ["medium", "large"];
const SITE_BACK = { label: "Back", systemImage: "chevron.left" } as const;
export const SYSTEM_MENU_EDGES = { top: concentricRadius(menuLayout.sheetRadius, pageMenuCards.padding), bottom: concentricRadius(concentricRadius(SCREEN_BOTTOM_RADIUS, FLOATING_SHEET_INSET), pageMenuCards.padding) } as const;

type PageMenuSheetWordsProps = { tabId: string; token: number; scroll: RefObject<ScrollViewInstance | null>; siteOpen: boolean; sideInset: number; clearsBottomInset: boolean; onContentHeight: (height: number) => void };

function PageMenuSheetWords({ tabId, scroll, token, siteOpen, sideInset, clearsBottomInset, onContentHeight }: PageMenuSheetWordsProps) {
  const ink = usePageMenuInk();
  const model = useMenuModel(tabId);
  const ask = useTranslationAsk();
  return (
    <ConfirmationDialog title="Translate with Google?" isPresented={ask !== null} onIsPresentedChange={(presented) => (presented ? undefined : releaseTranslationAsk(ask))} titleVisibility="visible">
      <ConfirmationDialog.Trigger>
        <NavigationStack key={token}>
          {siteOpen ? (
            <Toolbar>
              <SystemSitePage token={token} />
              <Toolbar.Content>
                <ToolbarItem placement="topBarLeading">
                  <Button label={SITE_BACK.label} systemImage={SITE_BACK.systemImage} onPress={() => closeMenuSubpageFromNative(token)} />
                </ToolbarItem>
              </Toolbar.Content>
            </Toolbar>
          ) : (
            <VStack spacing={0} modifiers={modifierList(ignoreSafeArea({ edges: "horizontal" }), clearsBottomInset ? null : ignoreSafeArea({ edges: "bottom" }), navigationBarHidden(true))}>
              <RNHostView>
                <View testID="systemPageMenuFill" style={[styles.fill, { backgroundColor: ink.solid, paddingHorizontal: sideInset }]} onLayout={contentLaidOut}>
                  <PageMenuWords tabId={tabId} model={model} onTranslate={askTranslation} nativeControls scrollRef={scroll} onContentHeight={onContentHeight} edges={SYSTEM_MENU_EDGES} />
                </View>
              </RNHostView>
            </VStack>
          )}
        </NavigationStack>
      </ConfirmationDialog.Trigger>
      <ConfirmationDialog.Actions>
        <Button label="Translate" onPress={() => confirmTranslation(ask)} />
      </ConfirmationDialog.Actions>
      <ConfirmationDialog.Message>
        <Text>Google will see this page’s address.</Text>
      </ConfirmationDialog.Message>
    </ConfirmationDialog>
  );
}

const styles = StyleSheet.create({
  anchor: { position: "absolute", width: 0, height: 0 },
  fill: { flex: 1 },
});
