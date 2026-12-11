{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the DOCX page view (plan 0043, workstream G): the pure
-- model's half of the page view as a mode of the DOCX reading view —
-- installing, the pagination reducers, goals, Alt+T place-keeping, parking,
-- the config row. The driver's jobs are exercised by
-- docs/plans/bench/pty_docx.py.
--
-- Everything here runs against small hand-built 'DM.DocModel's and
-- checkpoint lists, so it holds whatever the real parser and typesetter
-- (workstreams A and C) end up producing.
--
-- Spec.hs calls 'docxViewSpec' with its own @check@.
module DocxViewSpec (docxViewSpec) where

import qualified Data.ByteString as BS
import Data.Bits (xor)
import qualified Data.IntMap.Strict as IM
import Data.Maybe (isJust, isNothing, fromMaybe)
import qualified Data.Sequence as Seq
import qualified Data.Text as T

import Cmedit.Types
import Cmedit.TextBuffer
import Cmedit.Editor
import Cmedit.EditorState (ImageDoc(..), computeLayout, Layout(..), nEditingSettings)
import Cmedit.ConfigFile (parseConfigText, updateConfigText, configKeysHelp)
import Cmedit.Menu (Menu(..), MenuEntry(..), MenuAction(..), menuBar)
import Cmedit.Rtf (RtfDoc(..), RtfPar(..), RtfRun(..), RtfOrigin(..), defaultFmt, defaultPar, mkRtfDocFrom)
import qualified Cmedit.DocModel as DM
import qualified Cmedit.DocLayoutTypes as DL
import qualified Cmedit.DocLayout as DLay
import Cmedit.VecView (VecDoc(..), SceneSize(..))
import Cmedit.Scene (Scene(..))
import Cmedit.Geom (Rect(..))
import Cmedit.Dialog (Dialog(..))
import Cmedit.EditorDoc (nextFile, switchToFile)
import Cmedit.Render (refreshHighlight, renderEditor, Screen(..))
import Data.Array (elems)
import Data.List (isInfixOf)
import Cmedit.App (planDecode, imageHeaderDims, fallbackRequest, fallbackCandidates)
import qualified Cmedit.FontSys as FS
import qualified Cmedit.TextShape as TS
import Cmedit.Opc (deobfuscateFont)
import qualified Cmedit.PageStrip as St

docxViewSpec :: (String -> Bool -> IO ()) -> IO ()
docxViewSpec check = do
  configTests check
  installTests check
  pagingTests check
  goalTests check
  toggleTests check
  repaginateTests check
  parkingTests check
  menuTests check
  odttfTests check
  pictureTests check
  fallbackTests check
  review4Tests check

------------------------------------------------------------------------------
-- Fixtures

path0 :: FilePath
path0 = "/tmp/doc.docx"

-- | Reflow paragraphs: @n@ of them, each long enough to take a few lines.
reflowPars :: Int -> Seq.Seq RtfPar
reflowPars n = Seq.fromList
  [ defaultPar { rpRuns = [RtfRun (T.pack ("Paragraph " ++ show k ++ " " ++ concat (replicate 30 "word "))) defaultFmt], rpSpace = True }
  | k <- [0 .. n - 1] ]

rd0 :: RtfDoc
rd0 = mkRtfDocFrom (RtfFromContainer "DOCX") Seq.empty "" (reflowPars 40)

-- | Each reflow paragraph @k@ is canonical paragraph @2k@ (every other
-- source paragraph was empty and dropped by the reflow mapping).
parMap0 :: IM.IntMap Int
parMap0 = IM.fromList [ (k, 2 * k) | k <- [0 .. 39] ]

-- | A model with two sections: Letter portrait, then A4 landscape.
model0 :: DM.DocModel
model0 =
  let sp1 = DM.defaultSectProps
      sp2 = DM.defaultSectProps { DM.spPageW = DM.twipsT 16838, DM.spPageH = DM.twipsT 11906 }
  in DM.emptyDocModel
       { DM.dmSections = Seq.fromList [DM.Section 0 10 sp1 Seq.empty, DM.Section 10 10 sp2 Seq.empty]
       , DM.dmParCount = 80, DM.dmEstBytes = 1000 }

-- | Checkpoint of page @k@ (1-based): page @k@ starts at block @k-1@, whose
-- paragraph is canonical ordinal @8(k-1)@ (ten reflow paragraphs a page at
-- two ordinals each would be @20(k-1)@; eight makes pages and paragraphs
-- interleave unevenly). Pages 1-5 are in section 0, the rest in section 1.
cp :: Int -> DL.PageStart
cp k = (DLay.initialPageStart model0)
  { DL.psPage = k, DL.psBlock = k - 1, DL.psParOrd = 8 * (k - 1)
  , DL.psSect = if k <= 5 then 0 else 1, DL.psFirstOfSect = k == 1 || k == 6 }

-- | Open the fixture with a configuration and pixel caps.
openDocx :: Config -> Bool -> Editor
openDocx cfg gfx =
  let e = (newEditor (40, 100) cfg) { edGfxCaps = gfx, edGfxKitty = gfx }
  in docxDocLoaded path0 rd0 parMap0 Nothing Nothing e

pageCfg, reflowCfg :: Config
pageCfg = defaultConfig { cfgDocxView = PageViewPage }
reflowCfg = defaultConfig { cfgDocxView = PageViewReflow }

-- | The request the active document's pagination would answer.
want :: Editor -> DocWant
want ed = DocWant path0 (maybe 0 pvEpoch (edPageView ed))

parsed :: DocxParsed
parsed = DocxParsed model0 False False [] 0

-- | Play the layout job: post the model, then pages @1..n@ in one batch.
paginate :: Int -> Bool -> Editor -> Editor
paginate n done ed =
  let w = want ed
      ed1 = docxModelParsed w parsed ed
      have = maybe 0 (Seq.length . dxPages) (edDocx ed1)
  in docxPaged w have [ cp k | k <- [have + 1 .. n] ] done ed1

key :: Key -> Editor -> Editor
key k e = fst (update k e)

curPage :: Editor -> Int
curPage = maybe 0 pvPage . edPageView

pages :: Editor -> Int
pages = maybe 0 (Seq.length . dxPages) . edDocx

goal :: Editor -> Maybe PageGoal
goal = (>>= pvGoal) . edPageView

emptyScene :: Scene
emptyScene = Scene { scBounds = Rect 0 0 612 792, scCmds = [], scNotes = [] }

emptySize :: SceneSize
emptySize = SceneSize 1 1

------------------------------------------------------------------------------

configTests :: (String -> Bool -> IO ()) -> IO ()
configTests check = do
  check "docx-view defaults to auto" (cfgDocxView defaultConfig == PageViewAuto)
  check "docx-view = page parses" (cfgDocxView (fst (parseConfigText "docx-view = page\n" defaultConfig)) == PageViewPage)
  check "docx-view = auto parses" (cfgDocxView (fst (parseConfigText "docx-view = auto\n" defaultConfig)) == PageViewAuto)
  check "docx-view rejects other values" (length (snd (parseConfigText "docx-view = maybe\n" defaultConfig)) == 1)
  check "docx-view round-trips through the writer"
    (cfgDocxView (fst (parseConfigText (updateConfigText defaultConfig { cfgDocxView = PageViewAuto } "") defaultConfig)) == PageViewAuto)
  check "docx-view is in the --help key list" (any (T.isInfixOf "docx-view" . T.pack) configKeysHelp)
  let e0 = newEditor (40, 100) defaultConfig
  check "the Settings row 18 sets docx-view"
    (cfgDocxView (edConfig (applySettingRow 18 1 e0)) == PageViewPage
     && cfgDocxView (edConfig (applySettingRow 18 0 e0)) == PageViewAuto
     && cfgDocxView (edConfig (applySettingRow 18 2 e0)) == PageViewReflow)
  check "the lint rows moved past it, folder view, folder font, follow terminal, git status and the folder order rows (nEditingSettings is 28)" (nEditingSettings == 28)
  check "the Settings row 20 sets folder-view"
    (not (cfgFolderView (edConfig (applySettingRow 20 0 e0))) && cfgFolderView (edConfig (applySettingRow 20 1 e0)))
  check "the Settings row 21 sets folder-font (terminal, CMeDit Fine)"
    (not (cfgFolderFont (edConfig (applySettingRow 21 0 e0))) && cfgFolderFont (edConfig (applySettingRow 21 1 e0)))
  check "the Settings row 22 sets folder-follow-terminal (off by default)"
    (not (cfgFolderFollowTerm (edConfig e0)) && cfgFolderFollowTerm (edConfig (applySettingRow 22 1 e0))
     && not (cfgFolderFollowTerm (edConfig (applySettingRow 22 0 e0))))
  check "the Settings row 23 sets folder-git (on by default)"
    (cfgFolderGit (edConfig e0) && not (cfgFolderGit (edConfig (applySettingRow 23 0 e0)))
     && cfgFolderGit (edConfig (applySettingRow 23 1 e0)))
  check "the Settings row 28 is the linting master"
    (not (cfgLint (edConfig (applySettingRow 28 0 e0))) && cfgLint (edConfig (applySettingRow 28 1 e0)))

installTests :: (String -> Bool -> IO ()) -> IO ()
installTests check = do
  let r0 = openDocx reflowCfg True
  check "a DOCX has a page source" (isJust (edDocx r0))
  check "... and a page view (the invariant), off under docx-view = reflow" (isJust (edPageView r0) && not (pageViewOn r0))
  check "by default (auto) a DOCX opens its pages when the terminal draws pixels" (pageViewOn (openDocx defaultConfig True))
  check "... and its text when it does not" (not (pageViewOn (openDocx defaultConfig False)))
  check "... and its reflow view" (isJust (edRtf r0))
  check "reflow: no pagination is wanted" (isNothing (docxLayoutWant r0))
  let p0 = openDocx pageCfg False
  check "docx-view = page opens the page view without pixels" (pageViewOn p0 && docxPageOn p0)
  check "... and wants a pagination" (docxLayoutWant p0 == Just (want p0))
  check "... with an unknown page count" (maybe True (not . pvPagesKnown) (edPageView p0))
  check "... and nothing to draw before the model" (isNothing (pdfPageWant p0))
  let a0 = openDocx defaultConfig { cfgDocxView = PageViewAuto } False
  check "docx-view = auto, no pixels: reflow, waiting for caps"
    (not (pageViewOn a0) && maybe False pvAutoPending (edPageView a0))
  let a1 = pdfCapsArrived (setGfxCaps True False False a0)
  check "caps arriving switch an auto DOCX to its pages" (pageViewOn a1)
  check "docx-view = auto with pixels opens the pages" (pageViewOn (openDocx defaultConfig { cfgDocxView = PageViewAuto } True))

pagingTests :: (String -> Bool -> IO ()) -> IO ()
pagingTests check = do
  let p0 = openDocx pageCfg False
      w = want p0
      p1 = docxModelParsed w parsed p0
  check "the model is stored" (maybe False (isJust . dxModel) (edDocx p1))
  check "section sizes come from the model"
    (maybe False ((== 2) . Seq.length . dxSectSizes) (edDocx p1))
  let p2 = docxPaged w 0 [cp 1] False p1
  check "page 1's checkpoint makes page 1 drawable" (isJust (pdfPageWant p2))
  check "the want is (path, epoch, page 1)" (fmap pwPage (pdfPageWant p2) == Just 1)
  check "status while paginating: 1/1…" ("Page 1/1\x2026" `T.isInfixOf` T.pack (fst (statusRightInfo p2)))
  check "the status names the format" ("DOCX" `T.isInfixOf` T.pack (fst (statusRightInfo p2)))
  let p3 = docxPaged w 1 [cp 2, cp 3] False p2
  check "a batch at the right index is appended" (pages p3 == 3)
  check "pvPages follows the prefix" (maybe 0 pvPages (edPageView p3) == 3)
  check "a batch at the wrong index is dropped" (pages (docxPaged w 1 [cp 2] False p3) == 3)
  check "a batch for another epoch is dropped" (pages (docxPaged w { dwEpoch = dwEpoch w + 99 } 3 [cp 4] False p3) == 3)
  check "a batch for another file is dropped" (pages (docxPaged w { dwPath = "/x.docx" } 3 [cp 4] False p3) == 3)
  let p4 = docxPaged w 3 [cp 4, (cp 4) { DL.psPage = 5 }, cp 6] False p3
  check "a checkpoint that does not advance stops the pagination" (pages p4 == 4)
  check "... and ends it, with a note"
    (maybe False dxDone (edDocx p4) && maybe False (any ("no progress" `T.isInfixOf`) . map T.pack . dxNotes) (edDocx p4))
  let p5 = docxPaged w 3 [cp 4, cp 5, cp 6, cp 7] True p3
  check "done: the count is known" (maybe False pvPagesKnown (edPageView p5) && pages p5 == 7)
  check "done: no pagination is wanted" (isNothing (docxLayoutWant p5))
  check "a batch after done is dropped" (pages (docxPaged w 7 [cp 8] True p5) == 7)
  check "page sizes follow each checkpoint's section"
    (case edDocx p5 of
       Just dx -> docxPageSize dx 1 == (612, 792) && docxPageSize dx 7 == (fst (docxPageSize dx 6), snd (docxPageSize dx 6))
                  && abs (fst (docxPageSize dx 6) - 841.9) < 0.1
       Nothing -> False)
  check "the strip sees each page's own size"
    (case stripState (fst (update (KChar 'w') p5)) of
       Just (_, _, g, _, _) -> St.sgSize g 1 == (612, 792) && fst (St.sgSize g 7) > 800
       Nothing -> False)
  check "failure: an error, no want, the reflow untouched"
    (let f = docxLayoutFailed w "the file has changed on disk" p3
     in maybe False (isJust . dxError) (edDocx f) && isNothing (docxLayoutWant f)
        && isNothing (pdfPageWant f) && isJust (edRtf f))
  -- the done transition repaints pages that showed "…" for the total
  let t0 = docxModelParsed w parsed { dpTotals = True } p0
      t1 = docxPaged w 0 [cp 1] False t0
      t1' = pdfPageParsed (PageWant path0 (dwEpoch w) 1) 7 False (Right (emptyScene, emptySize, [])) t1
      t2 = docxPaged w 1 [cp 2] True t1'
  check "a page drawn before the total was known is redrawn once it is"
    (scenePage t1' == 1 && fmap pwPage (pdfPageWant t2) == Just 1)
  check "... but not without total fields"
    (let u1 = pdfPageParsed (PageWant path0 (dwEpoch w) 1) 7 False (Right (emptyScene, emptySize, []))
                (docxPaged w 0 [cp 1] False (docxModelParsed w parsed p0))
     in isNothing (pdfPageWant (docxPaged w 1 [cp 2] True u1)))
  where
    scenePage e = maybe 0 vdSeq (edPageView e >>= idVec . pvPic)

goalTests :: (String -> Bool -> IO ()) -> IO ()
goalTests check = do
  let p0 = paginate 3 False (openDocx pageCfg False)
      w = want p0
  check "Ctrl+G past the known pages goes as far as they go" (curPage (gotoLine "6" p0) == 3)
  check "... and leaves a goal" (goal (gotoLine "6" p0) == Just (GoalPage 6))
  let g1 = docxPaged w 3 [cp 4, cp 5] False (gotoLine "6" p0)
  check "the goal waits while the page is not laid out" (goal g1 == Just (GoalPage 6) && curPage g1 == 3)
  let g2 = docxPaged w 5 [cp 6, cp 7] False g1
  check "the goal lands when it is" (curPage g2 == 6 && isNothing (goal g2))
  let e1 = key (KEnd noMods) p0
  check "End while paginating sets a goal for the last page" (isJust (goal e1))
  let e2 = docxPaged w 3 [cp 4, cp 5] True e1
  check "... which lands when the pagination ends" (curPage e2 == 5 && isNothing (goal e2))
  let m1 = key (KPageUp noMods) (gotoLine "6" p0)
  check "a manual turn drops the goal" (isNothing (goal m1))
  check "Ctrl+G within the known pages turns at once" (curPage (gotoLine "2" p0) == 2 && isNothing (goal (gotoLine "2" p0)))
  let d0 = paginate 4 True (openDocx pageCfg False)
  check "Ctrl+G past the end of a finished pagination clamps" (curPage (gotoLine "99" d0) == 4)
  check "PgDn turns" (curPage (key (KPageDown noMods) p0) == 2)
  check "PgDn at the last known page stays" (curPage (key (KPageDown noMods) (gotoLine "3" p0)) == 3)
  check "the Go To dialog says page" (fmap dlgTitle (edDialog (fst (runAction MAGoToLine p0))) == Just "Go to Page")

toggleTests :: (String -> Bool -> IO ()) -> IO ()
toggleTests check = do
  let p0 = paginate 6 True (openDocx pageCfg False)
      p1 = gotoLine "4" p0                        -- page 4 starts at ordinal 24 = reflow paragraph 12
      r1 = key (KAltChar 't') p1
      rd = fromMaybe rd0 (edRtf r1)
      line12 = parLine 12 rd
  check "Alt+T leaves the page view for the reflow" (not (pageViewOn r1) && isJust (edRtf r1))
  check "... on the paragraph at the page's top" (rdTop rd == line12 && line12 > 0)
  let b1 = key (KAltChar 't') r1
  check "Alt+T straight back returns to the same page" (pageViewOn b1 && curPage b1 == 4)
  -- move the reflow window to paragraph 20 (ordinal 40: page 6 begins at 40)
  let r2 = r1 { edRtf = Just rd { rdTop = parLine 20 rd } }
      b2 = key (KAltChar 't') r2
  check "reflow → page lands on the page the paragraph begins on" (curPage b2 == 6)
  -- paragraph 9 (ordinal 18) begins on page 3 (which starts at 16)
  let b3 = key (KAltChar 't') r1 { edRtf = Just rd { rdTop = parLine 9 rd } }
  check "... a paragraph in mid-page maps to its page" (curPage b3 == 3)
  -- not paginated that far yet: a goal
  let q0 = paginate 2 False (openDocx pageCfg False)
      q1 = key (KAltChar 't') q0
      qrd = fromMaybe rd0 (edRtf q1)
      q2 = key (KAltChar 't') q1 { edRtf = Just qrd { rdTop = parLine 30 qrd } }
  check "reflow → page past the paginated prefix sets a paragraph goal" (goal q2 == Just (GoalPar 60))
  let q3 = docxPaged (want q2) 2 [ cp k | k <- [3 .. 9] ] False q2
  check "... resolved as the pages arrive" (curPage q3 == 8 && isNothing (goal q3))
  check "pageForOrd: a page starting at the paragraph" (fmap (`pageForOrd` 24) (edDocx p0) == Just (Just 4))
  check "pageForOrd: a paragraph inside a page" (fmap (`pageForOrd` 25) (edDocx p0) == Just (Just 4))
  check "pageForOrd: a continued paragraph is on the page it began"
    (let dx = (fromMaybe (error "no docx") (edDocx p0))
               { dxPages = Seq.fromList [cp 1, (cp 2) { DL.psParOrd = 0, DL.psResume = DL.BCPar 1 0 mempty }, cp 3] }
     in pageForOrd dx 0 == Just 1)
  check "Ctrl+F in the page view goes to the reflow view" (not (pageViewOn (fst (runAction MAFind p1))))
  check "a reflow-only DOCX still toggles to its pages"
    (pageViewOn (key (KAltChar 't') (openDocx reflowCfg False)))
  where
    parLine k rd = case rdCache rd of
      Just (_, _, _, starts) -> Seq.index starts k
      Nothing -> -1

repaginateTests :: (String -> Bool -> IO ()) -> IO ()
repaginateTests check = do
  let p0 = gotoLine "3" (paginate 4 False (openDocx pageCfg False))
      w = want p0
      s1 = docxStale w 3 p0
  check "a stale checkpoint re-paginates under a new epoch" (maybe 0 pvEpoch (edPageView s1) /= dwEpoch w)
  check "... dropping the checkpoints, keeping the model"
    (pages s1 == 0 && maybe False (isJust . dxModel) (edDocx s1))
  check "... and coming back to the page it was on" (goal s1 == Just (GoalPage 3))
  check "the old pagination's batches are now dropped" (pages (docxPaged w 0 [cp 1] False s1) == 0)
  let s2 = paginate 4 False s1
      s3 = docxStale (want s2) 2 s2
  check "a second mismatch does not re-paginate" (maybe 0 pvEpoch (edPageView s3) == dwEpoch (want s2))
  check "... it is noted" (maybe False (not . null . dxNotes) (edDocx s3))
  -- fonts arriving after a fontless pagination
  let fe = openDocx pageCfg False
      f0 = docxPaged (want fe) 0 [cp 1, cp 2] False (docxModelParsed (want fe) parsed { dpFontless = True } fe)
      f1 = fontsReady f0
  check "fonts arriving re-paginate a fontless DOCX" (maybe 0 pvEpoch (edPageView f1) /= maybe 0 pvEpoch (edPageView f0))
  check "... a DOCX with fonts is left alone"
    (let g0 = paginate 2 False (openDocx pageCfg False)
     in maybe 0 pvEpoch (edPageView (fontsReady g0)) == maybe 0 pvEpoch (edPageView g0))

parkingTests :: (String -> Bool -> IO ()) -> IO ()
parkingTests check = do
  let p0 = paginate 3 False (openDocx pageCfg False)
      wantOf e = DocWant (fromMaybe "" (edPath e)) (maybe 0 pvEpoch (edPageView e))
      -- open five more DOCX documents on top, each with a model and pages
      openAt k e = let e1 = docxDocLoadedNew ("/tmp/d" ++ show k ++ ".docx") rd0 parMap0 Nothing Nothing e
                       w = wantOf e1
                       e2 = docxModelParsed w parsed e1
                   in docxPaged w 0 [cp 1, cp 2] False e2
      many = foldl (flip openAt) p0 [1 .. 5 :: Int]
      inactive = [ dx | d <- edBefore many ++ edAfter many, Just dx <- [docDocx d] ]
  check "parked documents keep their checkpoints" (all (not . Seq.null . dxPages) inactive && length inactive == 5)
  check "parked documents drop their scenes"
    (all (\d -> maybe True (null . pvScenes) (docPageView d)) (edBefore many ++ edAfter many))
  -- trimming happens on a switch
  let sw = switchToFile 0 many
      kept = length [ () | d <- edBefore sw ++ edAfter sw, Just dx <- [docDocx d], isJust (dxModel dx) ]
  check "at most docxKeepModels inactive models stay in memory" (kept <= docxKeepModels)
  check "the active one keeps its model" (maybe False (isJust . dxModel) (edDocx sw))
  check "the live environments are the models held"
    (length (docxLiveEnvs sw) == kept + 1)
  check "a parked model is re-parsed on return (the want reappears)"
    (let back = foldl (\e _ -> nextFile e) sw [1 .. 5 :: Int]
     in case edDocx back of
          Just dx | isNothing (dxModel dx) -> isJust (docxLayoutWant back)
          _ -> True)
  check "a kept model's layout environment counts its font programs"
    (let heavy = many { edBefore = map fatten (edBefore many), edAfter = map fatten (edAfter many)
                      , edDocx = fmap fat (edDocx many) }
         fat dx = dx { dxFaceBytes = 200 * 1024 * 1024 }
         fatten d = d { docDocx = fmap fat (docDocx d) }
         sw' = switchToFile 0 heavy
         kept' = length [ () | d <- edBefore sw' ++ edAfter sw', Just dx <- [docDocx d], isJust (dxModel dx) ]
     in kept' <= 1)
  check "a view that does not draw the buffer keeps no highlight cache (it would hold the editor)"
    (isNothing (edHlCache (refreshHighlight p0))
     && isNothing (edHlCache (refreshHighlight (key (KAltChar 't') p0))))
  check "closing a document resets the highlight cache"
    (isNothing (edHlCache (key (KCtrlChar 'w') p0)))
  check "the oldest are the ones dropped"
    (let dropped = [ docPath d | d <- edBefore sw ++ edAfter sw, Just dx <- [docDocx d], isNothing (dxModel dx) ]
     in Just (Just path0) `notElem` map Just dropped || kept < docxKeepModels)

menuTests :: (String -> Bool -> IO ()) -> IO ()
menuTests check = do
  let p0 = paginate 3 True (openDocx pageCfg False)
      view e = concat [ entriesFor e k | (k, m) <- zip [0 ..] menuBar, menuTitle m == "&View" ]
      item a e = [ (lbl, acc) | MEItem lbl acc a' <- view e, a' == a ]
  check "View offers Reflow View in the page view" (map fst (item MATogglePageView p0) == ["&Reflow View"])
  check "Archive Contents stays, without Alt+T" (item MAArchiveView p0 == [("&Archive Contents", "")])
  check "the page view's switches lost their (PDF) suffix"
    (map fst (item MAPageFit p0) == ["F&it Width"] && map fst (item MAPageDrag p0) == ["Drag Selects Te&xt"])
  check "Alt+T in a DOCX toggles page and reflow, not the archive"
    (let (e1, effs) = update (KAltChar 't') p0 in not (pageViewOn e1) && null effs)
  check "Revert of a DOCX re-reads its document view"
    (any isContainerView (snd (runAction MARevert p0)))
  check "Save is still refused" (null (snd (runAction MASave p0)))
  where
    isContainerView eff = case eff of EffContainerView _ False -> True; _ -> False

odttfTests :: (String -> Bool -> IO ()) -> IO ()
odttfTests check = do
  let guid = "{01234567-89AB-CDEF-0123-456789ABCDEF}"
      keyBytes = reverse [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF]
      plain = BS.pack [0 .. 63]
      obf = BS.pack (zipWith (\i b -> if i < 32 then b `xor` (keyBytes !! (i `mod` 16)) else b) [0 :: Int ..] (BS.unpack plain))
  check "odttf: de-obfuscation undoes the XOR of the first 32 bytes" (deobfuscateFont guid obf == Just plain)
  check "odttf: it is its own inverse" (deobfuscateFont guid plain == Just obf)
  check "odttf: bytes past 32 are untouched" (fmap (BS.drop 32) (deobfuscateFont guid obf) == Just (BS.drop 32 plain))
  check "odttf: a key that is not a GUID is refused" (isNothing (deobfuscateFont "{nonsense}" obf))
  check "odttf: a program shorter than 32 bytes is XORed as far as it goes"
    (deobfuscateFont guid (BS.take 10 obf) == Just (BS.take 10 plain))

-- The page job's picture plan (review #3 S2): sizes come from the header, so
-- a picture the page's budget cannot hold is refused before it is decoded.
pictureTests :: (String -> Bool -> IO ()) -> IO ()
pictureTests check = do
  let be32 n = [ fromIntegral (n `div` (256 ^ k) `mod` 256) | k <- [3, 2, 1, 0 :: Int] ]
      le n k = [ fromIntegral (n `div` (256 ^ i) `mod` 256) | i <- [0 .. k - 1 :: Int] ]
      -- a PNG that is only its header: decoding it would fail
      png w h = BS.pack ([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52]
                         ++ be32 w ++ be32 h ++ [8, 6, 0, 0, 0])
      gif w h = BS.pack ([0x47, 0x49, 0x46, 0x38, 0x39, 0x61] ++ le w 2 ++ le h 2)
      bmp w h = BS.pack ([0x42, 0x4D] ++ replicate 16 0 ++ le w 4 ++ le h 4 ++ replicate 8 0)
  check "picture header: PNG" (imageHeaderDims (png 5600 5600) == Just (5600, 5600))
  check "picture header: GIF" (imageHeaderDims (gif 320 200) == Just (320, 200))
  check "picture header: BMP, bottom-up and top-down"
    (imageHeaderDims (bmp 640 480) == Just (640, 480) && imageHeaderDims (bmp 640 (2 ^ (32 :: Int) - 480)) == Just (640, 480))
  check "picture header: unknown formats are not guessed" (isNothing (imageHeaderDims (BS.pack [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])))
  check "a big PNG's reduced size is known before decoding"
    (case planDecode (png 5600 5600) (100, 100) of
       Right (Just px, _) -> px == 2800 * 2800
       _ -> False)
  check "a PNG past the whole page budget is refused outright"
    (either (const True) (const False) (planDecode (png 8000 8000) (100, 100)))
  check "a picture with no area is refused" (either (const True) (const False) (planDecode (png 0 10) (1, 1)))

-- The per-character fallback face (review #4 B2): a CJK fallback for a run
-- whose family is an installed Latin font must not be that Latin font.
fallbackTests :: (String -> Bool -> IO ()) -> IO ()
fallbackTests check = do
  let files = [ "/f/LiberationSans-Regular.ttf", "/f/LiberationSans-Bold.ttf"
              , "/f/NotoSansCJK-Regular.ttc", "/f/NotoSansCJK-Bold.ttc", "/f/DejaVuSans.ttf" ]
      latin = TS.mkFaceKey "Liberation Sans" False False
      latinBold = TS.mkFaceKey "Liberation Sans" True False
      cjkKey = TS.mkFaceKey "Noto Sans CJK SC" False False
  check "CJK fallback: the run's Latin family is not asked for"
    (T.null (FS.frFamily (fallbackRequest FS.ClsCJKSans latin)))
  check "CJK fallback: a CJK face comes first, not the literal Latin family"
    (take 1 (fallbackCandidates files FS.ClsCJKSans latin) == ["/f/NotoSansCJK-Regular.ttc"])
  check "CJK fallback: bold is kept"
    (FS.frBold (fallbackRequest FS.ClsCJKSans latinBold)
     && take 1 (fallbackCandidates files FS.ClsCJKSans latinBold) == ["/f/NotoSansCJK-Bold.ttc"])
  check "CJK fallback: a run that names a CJK family keeps it"
    (not (T.null (FS.frFamily (fallbackRequest FS.ClsCJKSans cjkKey))))
  check "the literal family is still reachable last (any font at all)"
    ("/f/LiberationSans-Regular.ttf" `elem` FS.substituteForClass files FS.ClsCJKSans (fallbackRequest FS.ClsCJKSans latin))

-- Review #4: complex scripts (B3), falling back from an auto page view
-- (S1), the view across a re-read (S3), and the nits.
review4Tests :: (String -> Bool -> IO ()) -> IO ()
review4Tests check = do
  let par t = defaultPar { rpRuns = [RtfRun t defaultFmt] }
      autoCfg = defaultConfig { cfgDocxView = PageViewAuto }
      openWith cfg gfx rd cx = docxDocLoaded path0 rd parMap0 Nothing cx ((newEditor (40, 100) cfg) { edGfxCaps = gfx, edGfxKitty = gfx })
  check "complex script: plain Latin, Greek, CJK need no fallback"
    (isNothing (complexScript (Seq.fromList [par "Hello \x03B1\x03B2 \x4E2D\x6587"])))
  check "complex script: Hebrew is found"
    (complexScript (Seq.fromList [par "abc", par "\x05E9\x05DC\x05D5\x05DD"]) == Just "Hebrew")
  check "complex script: Arabic, Devanagari, Thai, Khmer, Myanmar, Tibetan"
    (map charScript ['\x0627', '\x0915', '\x0E01', '\x1780', '\x1000', '\x0F40']
       == map Just ["Arabic", "Devanagari", "Thai", "Khmer", "Myanmar", "Tibetan"])
  let rtl = openWith autoCfg True rd0 (Just "Hebrew")
  check "auto never opens the pages of a Hebrew document, even with pixels" (not (pageViewOn rtl))
  check "... and does not wait for caps either" (not (maybe True pvAutoPending (edPageView rtl)))
  check "... and says why" ("Hebrew" `T.isInfixOf` edStatus rtl)
  check "... caps arriving do not switch it" (not (pageViewOn (pdfCapsArrived (setGfxCaps True False False rtl))))
  check "docx-view = page still shows its pages" (pageViewOn (openWith pageCfg False rd0 (Just "Hebrew")))
  check "Alt+T still shows its pages, with a note"
    (let e = key (KAltChar 't') rtl in pageViewOn e && "Hebrew" `T.isInfixOf` edStatus e)
  -- S1: an auto page view that cannot be shown falls back to the text
  let a0 = openWith autoCfg True rd0 Nothing
      af = docxLayoutFailed (want a0) "this document's body is not one the page view reads" a0
  check "auto page view failing falls back to reflow" (pageViewOn a0 && not (pageViewOn af))
  check "... with the reason" ("body" `T.isInfixOf` edStatus af)
  let m0 = openWith pageCfg False rd0 Nothing
      mf = docxLayoutFailed (want m0) "broken" m0
  check "a page view the user asked for stays, and says why it is empty" (pageViewOn mf && "broken" `T.isInfixOf` edStatus mf)
  let e0 = docxModelParsed (want a0) parsed { dpModel = DM.emptyDocModel } a0
  check "an empty model body while the reflow has text falls back too" (not (pageViewOn e0))
  -- S3: the view comes back after a re-read
  let r1 = gotoLine "4" (paginate 6 True (openDocx pageCfg False))
      back = restoreDocxView True True 4 0 (openDocx reflowCfg False)
  check "a re-read comes back in the page view, going to its page"
    (pageViewOn back && goal back == Just (GoalPage 4) && maybe False pvManual (edPageView back))
  check "a re-read from reflow stays in reflow"
    (not (pageViewOn (restoreDocxView False True 1 3 (openDocx pageCfg False))))
  check "... and keeps the reflow window's place"
    (maybe 0 rdTop (edRtf (restoreDocxView False True 1 3 (openDocx pageCfg False))) == 3)
  check "Ctrl+G 4 then the page view is on page 4" (curPage r1 == 4)
  let screenText e = let scr = renderEditor e in map cellChar (elems (scrCells scr))
  check "a DOCX's reflow hint bar offers Alt+T for the pages, not the archive"
    (let t = screenText (openDocx reflowCfg False) in "Pages" `isInfixOf'` t && not ("Archive" `isInfixOf'` t))
  -- an image-only document: an empty reflow view that does not fall over
  let img = openWith defaultConfig False (mkRtfDocFrom (RtfFromContainer "DOCX") Seq.empty "no text" Seq.empty) Nothing
  check "an image-only DOCX opens with an empty reflow view" (isJust (edRtf img) && isJust (edDocx img))
  check "... which scrolls and toggles without trouble"
    (let e = key (KAltChar 't') (key (KPageDown noMods) img) in pageViewOn e)
  -- nits
  let n0 = openDocx pageCfg False
      n1 = docxPaged (want n0) 0 [cp 1, cp 2] True (docxModelParsed (want n0) parsed n0)
  check "'laying out the pages' goes once the count is final"
    ("laying out" `T.isInfixOf` edStatus n0 && not ("laying out" `T.isInfixOf` edStatus n1))
  let f1 = key (KAltChar 't') (gotoLine "4" (paginate 6 True (openDocx pageCfg False)))
  check "reflow from page 4 puts the caret on the page's paragraph (Find starts there)"
    (maybe False (\rd -> posLine (rdCaret rd) == rdTop rd && rdTop rd > 0) (edRtf f1))
  let capW = want n0
      capped = docxPaged capW 0 [ cp k | k <- [1 .. DM.maxDocPages] ] True (docxModelParsed capW parsed n0)
  check "a pagination stopped at the page cap says so"
    (maybe False (any ("pages are laid out" `T.isInfixOf`) . map T.pack . dxNotes) (edDocx capped))

isInfixOf' :: String -> String -> Bool
isInfixOf' = isInfixOf
