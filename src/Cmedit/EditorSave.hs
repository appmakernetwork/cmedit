-- | Pure completion of a single supervised batch. A newer revision
-- stays dirty even if it was undone to the previous on-disk baseline.
module Cmedit.EditorSave where

import Data.Maybe (isJust, isNothing)
import qualified Data.Map.Strict as M
import qualified Data.Text as T
import Cmedit.EditorState
import Cmedit.EditorDoc
import Cmedit.EditorEdit (beginEdit, setDesired, maxUndo, ensureVisible)
import Cmedit.ConfigFile (Config(..))
import Cmedit.History (pushHist)
import qualified Data.Sequence as Seq
import Cmedit.TextBuffer
import qualified Cmedit.Csv as Csv

data Revision = Revision !Int !Encoding !LineEnding !Bool !Bool deriving Eq

revision :: Document -> Revision
revision d = Revision (docDocSeq d) (docEncoding d) (docLineEnding d)
                      (docFinalNewline d) (isJust (docCsv d))

-- The last flags record whether a whitespace edit was made and the
-- newline actually written. Apply them only if the revision still matches.
data Written = Written !FilePath !Revision !(Maybe DiskTime) !Buffer !Bool !Bool

-- Evaluated by the writer. Keep the whitespace pass and CSV serialisation
-- outside the input loop. Failed writes never install their fixups.
prepare :: Config -> Document -> (Buffer,Bool,Bool)
prepare cfg d =
  let source = currentBuffer d
      plain = isNothing (docCsv d)
      final = docFinalNewline d || (plain && cfgEnsureFinalNl cfg)
  in case if plain && cfgTrimTrailingWs cfg then trimTrailingWs source else Nothing of
       Just buf -> (buf,True,final)
       Nothing -> (source,False,final)

-- A file can still be edited or switched while its snapshot is written.
-- The batch owns its destinations until the final acknowledgement.
saveConflict :: Effect -> Bool
saveConflict = \case
  EffExportTo {} -> True
  EffImageOut {} -> True
  EffSaveTo {} -> True
  EffSaveAll -> True
  EffSaveAs {} -> True
  EffRevert {} -> True
  EffRestoreSession {} -> True
  EffRenamePath {} -> True
  EffDeletePath {} -> True
  EffDeletePaths {} -> True
  EffInlineCommit {} -> True
  EffPlanFileOp {} -> True
  EffRunFileOp {} -> True
  EffReplaceOnDisk {} -> True
  EffStageReplace {} -> True
  _ -> False

finishBatch :: [Written] -> Maybe String -> Editor -> (Editor,[Effect])
finishBatch _ _ ed | isNothing (edSaving ed) = noEff ed
finishBatch writes failure ed =
  let done = M.fromList [(p,w) | w@(Written p _ _ _ _ _) <- writes]
      result d = docPath d >>= (\p -> M.lookup p done)
      fixDoc d = case result d of
        Nothing -> d
        Just (Written _ rev@(Revision _ enc eol _ _) mt buf trimmed final)
          | rev /= revision d ->
              d { docModified = True, docSavedBuffer = buf, docSavedEnc = enc, docSavedEol = eol
                , docCsv = fmap Csv.markUnsaved (docCsv d), docCsvStash = Nothing
                , docDiskMtime = mt, docDiskChanged = False, docLastEdit = EKNone }
          | trimmed ->
              d { docFinalNewline = final, docCursor = clampPos (docCursor d) buf
                , docSelAnchor = fmap (\p -> clampPos p buf) (docSelAnchor d)
                , docUndo = pushHist maxUndo
                    (UndoState (docBuffer d) (docCursor d) (docSelAnchor d) False) (docUndo d)
                , docRedo = Seq.empty, docDocSeq = docDocSeq d + 1 }
          | otherwise -> d { docFinalNewline = final }
      active = captureDoc ed
      base = ed { edSaving = Nothing, edQuitting = edQuitting ed && isNothing failure
                , edBefore = map fixDoc (edBefore ed), edAfter = map fixDoc (edAfter ed) }
      ready = case result active of
        Nothing -> base
        Just (Written _ rev@(Revision _ enc eol _ _) mt buf trimmed final)
          | rev /= revision active ->
              base { edModified = True, edSavedBuffer = buf, edSavedEnc = enc, edSavedEol = eol
                   , edCsv = fmap Csv.markUnsaved (edCsv ed), edCsvStash = Nothing
                   , edDiskMtime = mt, edDiskChanged = False, edLastEdit = EKNone }
          | trimmed ->
              setDesired $ ensureVisible (beginEdit EKOther base)
                { edBuffer = buf, edFinalNewline = final, edCursor = clampPos (edCursor base) buf
                , edSelAnchor = fmap (\p -> clampPos p buf) (edSelAnchor base)
                , edEditSeq = edEditSeq base + 1, edDocSeq = edDocSeq base + 1 }
          | otherwise -> base { edFinalNewline = final }
      same = [ (p,(mt,buf)) | d <- allOpenDocs ed
             , Just (Written p rev mt buf _ _) <- [result d], rev == revision d ]
      (saved, effects) = savedBuffers same ready
  in case failure of
       Just err | isNothing (edDialog saved) -> noEff (setError err saved)
                | otherwise -> noEff saved { edStatus = T.pack err }
       Nothing | length same < length writes ->
         (saved { edStatus = "Saved snapshots. Newer edits remain unsaved" }, effects)
       _ -> (saved,effects)
